# S6: Shell UI

> Milestone M0 spike. Code: [`spikes/src/s6.rs`](../../spikes/src/s6.rs), pages `spikes/src/pages/s6-*`. Run: `cargo run -- --spike=s6 [--layout=chrome-first|plan|overlay|native] [--scheme=isolated|local|plain] [--persona-factory] [--shots]` from `spikes/`.
> Checked on Windows 11 x64 with `cef` `156.7.0+156.0.31` (Chromium 156), November 2026.

## Result

**The shell works as planned, the window layout does not.**

- Serving the shell from `renegade://shell`, calling Rust with `fetch("renegade://rpc/…")`, pushing events into the shell, and keeping web pages away from `renegade://`: all work, with numbers below.
- An overlay view above the shell works.
- **A Chrome style tab view cannot simply sit on top of the shell view.** CEF accepts a Chrome style view in a window only if it is added before any Alloy style view, and a window accepts **one Chrome style view in its whole life**: after the first is taken out, a second is still refused. So "several Chrome style tabs, one shown at a time, in one Views window" is impossible.
- **What works for several Chrome style tabs:** create them as **native child windows** of the shell window (`browser_host_create_browser` with a parent window handle) instead of Views children. Many fit in one window, each keeps running, and showing one and hiding the others works. The shell's overlay can then no longer cover them; a small **owned, frameless window** can (as Chrome's own address bar dropdown does).

Together with [S5](S5-extensions.md) this settles O13 (details at the end).

## The scheme and the bridge

| Need | How | Observed |
|---|---|---|
| Register `renegade` | `App::on_register_custom_schemes` → `SchemeRegistrar::add_custom_scheme("renegade", STANDARD \| SECURE \| CORS_ENABLED \| FETCH_ENABLED \| DISPLAY_ISOLATED)`. Runs in every process | `location.origin` is `renegade://shell`, `isSecureContext` is true |
| Serve shell files | `register_scheme_handler_factory("renegade", "", factory)` on the global context; `SchemeHandlerFactory::create(browser, frame, scheme, request)` returns a `ResourceHandler` | Pages, scripts, images served from memory |
| UI → Rust | `fetch("renegade://rpc/<command>", { method: "POST", body })`; the handler reads `Request::post_data()` | Works. First call 19 to 27 ms (process warm-up), then **0.65 to 0.7 ms per round trip** (200 calls, debug build) |
| Cross-origin call | `renegade://shell` → `renegade://rpc` is cross-origin, so the answer carries `Access-Control-Allow-Origin: renegade://shell` | Works. Calling the shell's own origin (`renegade://shell/rpc/…`) works too and needs no CORS: simpler |
| Rust → UI | `Frame::execute_java_script("renegade.dispatch({…})")` on the shell's main frame | Arrives in 0 to 1 ms |
| Dropdown over everything | a second Alloy view, `Window::add_overlay_view(view, DockingMode::CUSTOM, can_activate)` → `OverlayController::set_bounds`, `set_visible` | Drawn above the shell (picture below) |

The rpc handler runs on the IO thread. Anything that touches views (layout, overlays) is posted to the UI thread.

## Keeping web pages out

An ordinary page in a tab (on a persona's request context) tried: `fetch` of a shell page, `fetch` POST to `rpc` with and without `no-cors`, `<img>`, `<script>`, `<iframe>`, `window.open`, and navigating itself to `renegade://shell/`.

| Configuration | What happened |
|---|---|
| Scheme `DISPLAY_ISOLATED` (default), handler only on the shell's context | **All refused by the engine.** Nothing reached the handler or `on_before_browse`; the page stayed where it was |
| Scheme `LOCAL` | Same |
| Same, plus the handler also registered on the persona's context | Same: the isolation flag alone stops every attempt |
| No isolation flag, handler only on the shell's context | Fetches, image, script and frame fail (no handler for the scheme in that context). **The navigation is allowed**: the page leaves for `renegade://shell/` and fails there |
| No isolation flag, handler on the persona's context too | **Every request reaches the handler**, including the `no-cors` POST to `rpc`. Only the handler's own check (403) stops it |

What the handler can see to make its check:

- `browser` and `frame` are passed to `create`. Checking the **browser's identity** (the shell's and its overlays' browsers, recorded when they are created) works for every kind of request.
- `Origin` does **not** work: the shell's own requests carry `Origin: null` (a custom standard scheme serialises as an opaque origin there), a web page's cross-origin `fetch` carries its real origin, and `no-cors` requests and subresources carry none.
- The request context also tells them apart (`RequestContext::is_global` was true for the shell, false for the page).

So the rule for M1, three layers: the scheme is `DISPLAY_ISOLATED`; its handler is registered only on the shell's own request context, never on a persona's; and the handler serves only browsers it created for the shell. `rpc` commands must not trust `Origin`.

## Window layout

The plan ([ARCHITECTURE §9](../ARCHITECTURE.md#9-shell-ui-and-the-bridge)): one shell view fills the window, tab content views lie on top at the rectangle the UI reports, overlays above both. Tried in one window, a root `Panel` without a layout manager, shell view as a child, content views placed with `View::set_bounds` from the rectangle the shell sends:

| Layout (`--layout=`) | Tab views | Result |
|---|---|---|
| `plan` | Chrome style, added after the Alloy shell | **Refused**: `Cannot add multiple Chrome style BrowserViews`. The tab's browser is never created |
| `overlay` | Chrome style, as an overlay of the window | **Refused**, same error |
| `chrome-first` | Chrome style, added **before** the shell | **Works** for one tab: shell, tab and dropdown overlay all show and work |
| `chrome-first`, then switch tabs | remove tab A's view, add tab B's (also at index 0) | **Refused** for B, same error. A's browser lives on hidden (its page kept counting, `visibilityState` "hidden") and can be added back. B is never created |
| `native` | Chrome style **native child windows** (`WindowInfo::set_as_child(window handle, rect)`, `runtime_style: CHROME`, `browser_host_create_browser`) | **Works** for several tabs: both created in the same window, both alive, switched with `ShowWindow` and `BrowserHost::was_hidden`; the hidden page keeps running and reports "hidden" (from hiding its window: `was_hidden` turned out to do nothing for Chrome style, see "Tabs that cannot be seen") |

With native child windows:

- The engine ignores the requested bounds and the "start hidden" style at first and fills the window; moving them afterwards with `SetWindowPos` works.
- Above the shell's content (`HWND_TOP`) they cover the Views overlay too. Below it (`HWND_BOTTOM`) the shell hides them completely. A Views overlay is drawn inside the window's own surface, so it cannot sit between them.
- A **frameless top-level window owned by the main window** (`WindowDelegate::is_frameless`, `parent_window`, `initial_bounds`) is drawn above the tabs. That is how a dropdown has to work in this arrangement.
- Placing them needs Views coordinates (DIP) turned into the window's client pixels. The spike's conversion (scale × point) came out about one title bar too high; CEF has `display_convert_screen_rect_to_pixels` for exactly this on Windows. Not a blocker, just care.

Pictures (`--shots`, Windows Graphics Capture of the spike's own window): shell plus dropdown overlay in the `chrome-first` layout; native tab B in the content area with the owned dropdown window above it.

## What this means for O13

From S3, S5 and this spike together:

| Arrangement | Extensions see tabs? | Several tabs in one window? | Overlays above tabs | Verdict |
|---|---|---|---|---|
| Views, Alloy style tabs | Content scripts, messaging, `scripting`, network rules: yes. `chrome.tabs`: **no** | Yes | Views overlays | Works today; tab-managing extensions break |
| Views, Chrome style tabs | Yes | **No**: one Chrome style view per window, ever | Views overlays | Ruled out |
| Native child windows, Chrome style tabs | Yes (Chrome style; same browser type S5 tested) | Yes | Owned frameless windows only | **Recommended** |
| One top-level window per tab | Yes | n/a | n/a | Not a browser window anyone wants |

Recommendation: shell and dropdowns as Views (Alloy) on the shell's own context; every tab a Chrome style native child window on its persona's context; popups that must cover a tab (address bar list, persona switcher, extension popups) as owned frameless windows. To check early in M1: keyboard focus moving between the shell and native tabs, and that `chrome.tabs` lists native-hosted tabs (assumed from S5, not re-tested here).

## Surprises

1. The Chrome style view must be added **before** any Alloy style view of the same window; afterwards it is refused with the same error as a second Chrome style view.
2. A window keeps the right to its first Chrome style view even after that view is removed.
3. Laying out a panel happens **synchronously** inside `add_child_view`: a layout callback that reads shared state while the caller still holds it mutably borrowed panicked (`RefCell already mutably borrowed`). Copy what is needed first.
4. The shell's requests carry `Origin: null`.
5. Native child browsers start full-window and visible whatever `WindowInfo` says.
6. Shutting down with native child browsers did not finish in the spike (the process had to be stopped): closing needs its own sequence in M1. Solved in M1, see below.

## Found in M1: native tab windows in practice

M1's first slice built the D16 layout for real (`crates/renegade-engine-cef`): a Views window, an Alloy shell view filling it, two and more Chrome style tabs as native child windows. Checked on the same machine (one monitor, scale 1.5), `cef` `156.7.0+156.0.31`. What differed from the notes above, and what it took:

| | What happened | What the engine does |
|---|---|---|
| Placement | `View::convert_point_to_screen` leaves out the window frame: tabs landed one title bar too high and one border too far left (the "scale × point was off" above). `display_convert_screen_rect_to_pixels` does not help, because its input point is already wrong | Shell DIP are client DIP (the shell fills the client area), so client pixels = DIP × `Window::display().device_scale_factor()`, rounded out to cover the rectangle. Checked again on every resize and window move (a monitor with another scale), but a tab's window is touched only when its rectangle or visibility changed: see "The window frame" below |
| A new tab window | CEF shows it and gives it keyboard focus **after** `on_after_created`, so a tab hidden there comes back, on top, holding the focus | Place and hide it in a task posted from `on_after_created`. A hidden tab that gets focus hands it back at once to the view that last had it |
| Focus back to the shell | Views keeps treating the shell as its focused view while a tab's native window has the real (Win32) focus. `View::request_focus` on the shell and a click on the shell both leave the keys going to the tab, and no focus callback fires | Win32 `SetFocus` on the top-level window when the app focuses the shell: F6, Ctrl+L, or a click on the address bar, which the shell page reports itself (`rpc/focusShell`) once the click has landed. Not on mouse down: the first version did it from a `WH_MOUSE` hook, and moving focus in the middle of a click lost the click (the owner's "every click is a double click" in the PR 4 hand test) |
| What the shell page knows | Nothing. Because Views never moves focus away from the shell, the shell's page gets no `blur` or `focus` event when a tab takes or gives back the keyboard: a text field focused in the shell keeps its focus ring and caret while typing goes to the page | The engine reports focus itself (`EngineEvent::FocusChanged`, from its own decisions above and from `on_got_focus` of tabs); the app pushes it into the shell page, which focuses or blurs its field to match |
| Window activated again | Views gives focus to its own last focused view, the shell, so a tab that had focus loses it | Remember the focused view at deactivation and give it focus again after activation, unless a mouse button is down (`GetAsyncKeyState`): then a click is activating the window, it decides where focus goes, and moving focus under it would lose it |
| Closing one tab | `close_browser(false)` with `DoClose` left at false sends the close to the tab's **own** CEF child window, not to ours: the tab closes alone | Nothing to do; Ctrl+W just works |
| Closing the window | Our `can_close` is not asked again as tabs close (their close notification goes to their own windows): S6 surprise 6 | `can_close` closes every tab and says no; the last tab's `on_before_close` closes the window again, now with only the shell left. The process ends 250 to 400 ms after the close click |
| Keys | `KeyboardHandler::on_pre_key_event` sees Ctrl+Tab, Ctrl+1, Ctrl+W, F6 in Chrome style tabs before Chrome's own shortcuts, and in the Alloy shell | App shortcuts are decided there |
| Ctrl+T in a tab | Chrome opens a window of its own (new tab page) | `default_client` hides and closes it; it takes window activation for a moment. Filtering Chrome's commands (`CommandHandler::on_chrome_command`) would stop it earlier: not done yet |
| `--disable-extensions-except=` (empty list) | Keeps out the four extensions registered for Chrome in this machine's registry: no `Extensions/` folder, no trace in `Preferences` | Always passed (D15) |

How it was checked: the app logs focus at `RENEGADE_LOG=debug` (which view CEF says has focus, and which window has Win32 focus), and a local script drove the window with messages posted only to its own windows, reading the UI thread's keyboard focus with `GetGUIThreadInfo`. Posted messages need no foreground, but they do not reach a `WH_MOUSE` hook and do not activate the window the way a real click does. So two things were **not** checked with real input: a click on the shell taking focus from a tab, and Tab past the last field moving between shell and tab (`FocusHandler::on_take_focus`). Opening a link with `target=_blank` as a tab (`on_before_popup`, `on_open_urlfrom_tab`) was not checked either. All three are in the manual checks of the M1 pull request.

### Shell UI v0 (M1, second slice)

- The bridge was built as recommended above, with the same-origin form: `fetch("rpc/<command>")` from `renegade://shell/`. The resource handler answers asynchronously: `open` sets `handle_request` to false, the app answers on the UI thread, then `Callback::cont`.
- A tab showing `renegade://newtab/` needs a handler on the tab's own context. It gets one per public host (`register_scheme_handler_factory` with a domain), never one for `shell`. With `DISPLAY_ISOLATED` a `data:` page's `fetch` (also `no-cors` POST to the RPC), `<script>` and `<iframe>` to `renegade://` are refused before any handler runs; the probe page on `renegade://test/` shows it.
- Clicks in the shell must not change what is under the mouse. The first v0 rebuilt the tab list on every state push, and every focus change pushed the state, so a click that moved focus replaced its own button between mouse down and mouse up and was lost. Now the app pushes only changed state, and the shell updates its rows in place and selects a tab on press, like other tab strips.
- A strict `Content-Security-Policy` on every `renegade://` response blocks inline `<style>` and `style=` too: shell and page CSS live in files.
- `CommandHandler::on_chrome_command` sees Ctrl+N, Ctrl+H, F1 and menu commands of a Chrome style tab; returning true refuses them. Command numbers come from `cef_id_for_command_id_name`, which libcef exports but the `cef` binding lacks: `renegade-engine-cef` declares it.

### The window frame (M1, third slice)

The owner's hand test of PR 5 found that the window could not be resized, maximized or minimized, and that the page flashed black while the window was dragged. Both had been there since the first slice.

- **The binding's defaults are not CEF's.** For every delegate method a handler leaves out, the `cef` binding's `wrap_*!` macros answer `Default::default()`: 0, false, or an enum's first value. CEF's own C++ default can differ. `WindowDelegate::CanResize`, `CanMaximize` and `CanMinimize` are true in C++, so leaving them out gave a window of fixed size with neither button. Every method of the handlers we implement whose C++ default is not zero is now written out: those three and `CanClose` on the window, `IsChromeAppMenuItemVisible`, `IsChromeAppMenuItemEnabled`, `IsChromePageActionIconVisible` and `IsChromeToolbarButtonVisible` on the command handler, and `GetChromeToolbarType` (C++: `CEF_CTT_NONE`, binding: `UNKNOWN`) on the shell's view. Left as the binding has them: `WithStandardWindowButtons` and `AcceptsFirstMouse` (macOS only), and `GetDelegateForPopupBrowserView` (the shell opens no popups). **When adding a handler, compare its C++ header's defaults with the binding's for every method left out.**
- **Moving the window must not touch the tabs.** `on_window_bounds_changed` fires for every step of a drag. It placed every tab's native window again (`SetWindowPos` with `SWP_SHOWWINDOW`) and called `was_hidden(false)` on its browser, though nothing had changed: the page went black and came back on every step. Placing a tab now does nothing when its client rectangle and visibility are the ones it already has, so a move touches no tab and a resize places each tab once.
- The window has a minimum size of 640 × 400 DIP (`ViewDelegate::GetMinimumSize` on the window).
- Saved bounds: maximized, the window reports its maximized rectangle; the app keeps the last normal rectangle and stores that with the maximized flag, and `GetInitialBounds` plus `GetInitialShowState` (maximized) open it maximized with that rectangle to restore to. While minimized nothing is reported, so a window closed while minimized comes back as it was before.

How it was checked (one monitor at scale 1.5, Windows 11), with real input (`SendInput`, only while the machine was idle). The build before the fix has no `WS_THICKFRAME`, `WS_MAXIMIZEBOX` or `WS_MINIMIZEBOX` on its window; the fixed build has all three. On the fixed build:
- A drag of the title bar placed no tab: 160 steps, none in the debug log.
- A drag of the right edge placed each tab once per step.
- The bottom-right corner, dragged far in, stopped at a client area of exactly 640 × 400 DIP.
- Maximize, restore (back to the same rectangle) and minimize work with the buttons Windows draws.
- Closed maximized, the window opens maximized, and restore goes back to the size before maximizing (one pixel of DIP rounding).
- Closed while minimized (`SC_CLOSE`, as the taskbar's *Close window* sends), it opens normally where it was; maximized, then minimized, then closed, it opens maximized.

Restoring from the taskbar was not checked (the script restored with `ShowWindow`).

**Not reproduced: the black flash.** Screen captures of the whole client area after every step of 160 drag steps (four tabs, window occlusion on, as the owner runs it) found no black in the build before the fix either. So the fix rests on the code: placing and showing every tab again on each step was the only work Renegade did on a move, and it no longer happens. The owner's hand check decides.

**Also found: the hit test does not match the drawn caption buttons.** The window's `WM_NCHITTEST` answers place the caption buttons narrower than Windows draws them: about 34 DIP each instead of 46, at scale 1.5. The left part of the drawn maximize button answers `HTMINBUTTON`, and most of the drawn minimize button answers `HTCAPTION`. Clicks follow the drawn buttons, so all three work. A script that clicks where the hit test says gets maximize for minimize; this one did, until it clicked the drawn buttons. Windows 11's snap layouts menu was the worry, since Windows says it follows the hit test's maximize button. Checked in M1 (PR 11): with the pointer resting on the left part of the drawn maximize button, where the hit test answers `HTMINBUTTON`, the menu opens all the same. Renegade has no hit-test code: the answers come from Views or from Windows' default handling.

### Everyday basics (M1, fourth slice)

What a Chrome style tab in a native child window does by itself, and what it took. Checked with posted messages and, while the machine was idle, with real input; `renegade://test/everyday` has the fixtures.

| | What happened | What Renegade does |
|---|---|---|
| Find | Ctrl+F shows Chrome's find bar at the top right of the tab: match count, Enter and Shift+Enter, Esc closes it (the current match stays selected, as in Chrome) | Ctrl+F is an app shortcut: the tab takes the keyboard and gets `execute_chrome_command(IDC_FIND)`, so it works from the address bar too |
| Zoom | `BrowserHost::zoom` steps like Chrome and is per site (another tab of the site follows); Chrome shows its zoom bubble for a moment; Ctrl+wheel works by itself. There is no zoom callback. The levels reach the profile's `Preferences` about ten seconds after a change, or at a normal close: a change made a second before closing is kept (checked again in M4, below; the loss seen in M1 was the check's own doing) | Ctrl+plus, minus and 0 are app shortcuts; the engine reads `zoom_level` every half second and reports changes; the shell shows the zoom when it is not 100 % |
| Context menu | Chrome's: new window, incognito, Cast, QR code, Google search and Lens… View page source and Inspect would open Chrome windows | `on_before_context_menu` keeps only in-tab commands, no submenus, tidy separators. View source (also Ctrl+U) becomes a Renegade tab (blank for a `renegade://` page). Save link and image as ask where to save |
| DevTools | Inspect opens DevTools in a window of its own, but its browser takes the tab's client: it became the tab (title, placement) | `on_before_dev_tools_popup` gives it a client that only counts it |
| Full screen | Page full screen and F11 resize the tab's own window to the screen, but it is a child of ours: it lands offset over the shell, and the window stays as it was | `on_fullscreen_mode_change`: the app puts the window in full screen (`Window::set_fullscreen`) and the shell lays the tab over the whole window; the tab is placed again even if its rectangle looks unchanged. F11 is an app shortcut; Esc leaves (and still reaches the page). The window comes back as it was, maximized or not |
| Dialogs | alert, confirm, prompt: Chrome's tab-modal dialogs inside the tab. beforeunload: Chrome's "Reload site?" and "Leave site?" dialogs, separate windows owned by ours. Nothing reports a "Leave site?" answered with Cancel | Every close request goes to Chrome again: the engine used to mark a tab as closing once and skip later requests, so after a Cancel neither Ctrl+W nor closing the window worked any more |
| File chooser | The Windows open dialog, owned by our window | Nothing |
| Permissions | Chrome's bubbles near the top left of the tab, for `renegade://test` too | Nothing until M3 |
| Print | Chrome's print preview inside the tab (Ctrl+P typed in the Alloy shell printed the shell page with the system dialog) | Ctrl+P is an app shortcut: `BrowserHost::print` on the tab |
| Downloads | Without a handler Chrome style downloads by itself. With one, `can_download` must say yes (the binding's default refuses). Chrome still pops up its download bubble. Finished files carry `Zone.Identifier` with `ZoneId=3` and the page and file URLs. A `renegade://` link with `download` downloads nothing and its Save link as is greyed out; a response with `Content-Disposition: attachment` downloads | The engine saves to the Downloads folder under a safe, unique name, reports progress, opens a file (`ShellExecuteW`) or its folder (`explorer /select`) only on request, and cancels. The bubble is off through the `download_bubble.partial_view_enabled` preference |
| Preferences | `RequestContext::set_preference` returned 0 for every preference. The binding passes an empty `CefString` as a null pointer, and CEF refuses a null `error` before anything else | Pass a non-empty string as `error` |

### The program folder's permissions (M1 follow-up)

Chromium starts a few services inside an AppContainer, and on Windows such a process starts only if the AppContainer may read and execute the program. A plain folder does not allow that: a build's `target\sandboxed\…`, or a folder under `%LOCALAPPDATA%`, where a per-user install goes. Chromium then logs (in `logs\engine.log` at `RENEGADE_LOG=debug`):

```
ERROR:sandbox\policy\win\sandbox_win.cc:805] Sandbox cannot access executable …\renegade.exe. Check filesystem permissions are valid. See https://bit.ly/31yqMJR.: Access is denied. (0x5)
```

Checked on the sandboxed release build (`cef` `156.7.0+156.0.31`, Chromium 156.0.8078.100), each run with a fresh profile:

| Service | Folder as built | With the permission |
|---|---|---|
| On-device model (sandbox `kOnDeviceModelExecution`, a less privileged AppContainer) | Chromium starts it by itself 180 s after start, to rate the device for its on-device AI (Gemini Nano). It fails with the error above, then `Unexpected on_device_model service disconnect`; `optimization_guide.on_device.performance_class` in `engine\Local State` becomes 7 (`kServiceCrash`) | It starts. The class becomes 8 (`kGpuBlocked`): the service logs "Unable to get gpu adapter". Not looked into: nothing in Renegade uses this service |
| WebXR's device service (`XRDeviceService`, sandbox `xr_compositing`) | A page's `navigator.xr.isSessionSupported('immersive-vr')` starts it; it fails with the error above at once, and the answer is `false` | It starts and answers; `false` on this machine |

- **What Chrome does.** Its installer grants read and execute, inherited by every file, to two capability SIDs: `chromeInstallFiles` (`S-1-15-3-1024-3424233489-…`) and `lpacChromeInstallFiles` (`S-1-15-3-1024-2302894289-…`). Chromium's sandbox gives its AppContainers these capabilities. Chrome's own install folder shows both; under Program Files it also inherits ALL APPLICATION PACKAGES and ALL RESTRICTED APPLICATION PACKAGES from Windows.
- **The fix.** Either pair works here: the two capability SIDs, or the two groups (`*S-1-15-2-1` and `*S-1-15-2-2`, each `(OI)(CI)(RX)` with `icacls`). The capabilities are narrower: only the sandboxes of Chromium-based browsers hold them, while the groups let every Store app read the folder. So Renegade grants the capabilities. `scripts/build-sandboxed.ps1` sets them on its output folder (the full SIDs are there; Windows derives them from the names with `DeriveCapabilitySidsFromName`). The installer sets them on the install folder, and the portable launcher on its own (M8, D74).
- **A failure sticks.** Chromium stores the rating with its version (`performance_class_version`) and rates again only when the version changes. A profile that first ran from a folder without the permission keeps `kServiceCrash` after the permission is fixed: rerun with the permission, it made no second try at 180 s. That is why the error appeared only once in M1.
- **What pages lose (rule 8).** Without the permission, WebXR's immersive sessions (`immersive-vr`, `immersive-ar`), since the service that finds and drives a headset cannot start. Not tried with a headset: this machine has an OpenXR runtime registered and answers `false` either way. `inline` sessions answer `true` either way. Chromium's built-in AI APIs (`LanguageModel`, `Summarizer`) answered `unavailable` in a fresh profile, and a local page calling them did not start the on-device model service. They need the Gemini Nano model, which only the component updater fetches, and that is off (D20). `navigator.ml` (WebNN, whose model compiler also runs in an AppContainer) is not in this build.
- **Not seen.** Chromium's other AppContainer sandboxes did not start in these runs: the Media Foundation CDM, the print compositor in its LPAC form, the network service when sandboxed, the proxy resolver, WebNN's compiler. They make the same check on the same program, so the same permission should cover them. Not checked.

### The shell's input window (M1 follow-up)

The owner found that the page in the current tab sometimes stopped taking clicks and the mouse wheel, while the shell kept working, after switching to another program and back. Changing tabs and coming back fixed it.

- **What happens.** Chromium gives every windowed page on Windows an input window of its own, `Chrome_RenderWidgetHostHWND`, as big as the page. The shell's is a child of our window, like the tabs' windows, and covers the whole client area. While the shell is hidden, Chromium hides that window and moves it into a hidden window of its own (`Chrome_WidgetWin_0`). The shell is hidden when the window is minimized, or covered whole, since Chromium's occlusion tracking then calls it hidden; a maximized program brought up with Alt+Tab covers it whole. When the shell shows again, Chromium moves its input window back into ours with `SetParent`, and a window moved in goes on top of its new siblings: above the tabs' windows. The page still draws, but Windows gives the mouse to the topmost child under the pointer, now the shell's input window, which hands it to the shell. Changing tabs fixed it because placing a tab puts its window on top again (`SetWindowPos` with `HWND_TOP`).
- **How it was found.** With no input at all: the window minimized and restored (`ShowWindow` without activation), and another window laid over it for six seconds. After each, `WindowFromPoint` at the page's centre named the shell's input window instead of the tab's window, and that input window came first among our window's children. A WinEvent hook on Renegade's process showed the moves: `hide` and `parentchange` into the hidden window, then `parentchange` and `show` back. `EVENT_OBJECT_REORDER` on our window came with the minimize but not with the cover, so it is no signal.
- **What the engine does.** It watches `EVENT_OBJECT_PARENTCHANGE` in its own process (`SetWinEventHook`, out of context, delivered by the UI thread's message loop). When a window moves into ours, the engine puts every tab's window back on top (`SetWindowPos` with `HWND_TOP`, without moving, sizing or activating). That happens once per restore or uncover. A move into any other window, such as inside a tab's own window, is left alone.
- **Checked** with `tests/platform/tab-input.ps1`, which sends no input. With the hook switched off, the mouse went to the shell's input window after a minimize and after a cover; with it, to the tab every time.
- **The owner's log fits.** Win32 focus went back to the tab 4 ms after the window was activated again. When the window was next deactivated, about 11 s later, focus was in the shell window, and no "got focus" line came in between. That is what a click on the page should do when it reaches the shell's input window: focus goes to the shell's window, and since Views treats the shell as focused already, no focus callback fires and nothing is logged. A tab that was only hidden would still have taken the click itself. Not reproduced with a real click: the machine was in use.
- **Switching off occlusion tracking is no fix.** With `--disable-features=CalculateNativeWinOcclusion`, the shell stayed "visible" while its window was covered, and its input window did not move. But a minimize still hid the shell and put its input window on top when the window came back. So Alt+Tab to a maximized program would be fixed, and minimize and Win+D (which minimizes every window) would not. Occlusion tracking stays on: it hides the shell while the window is covered, as Chromium means it to.
- **Also seen.** The tabs are never hidden this way. Through a minimize and a cover, the page kept `document.visibilityState` "visible" and ran `requestAnimationFrame` at about 140 frames a second. Chromium hides the shell, not the tabs in their own child windows. That costs power, not function. It also meant occlusion tracking hid nothing of a tab's page. Handled since: see "Tabs that cannot be seen" below.
- **With the display off** (found in M2, in a night run of `tests/platform/tab-input.ps1`), Chromium treats every window as hidden, even an uncovered one, and a window made topmost. A Renegade started then shows a blank window. The shell is hidden (its input window waits in Chromium's hidden window), so its `ResizeObserver` never sends `layout`, and the tab stays at 0×0: the point in the page is Renegade's window itself, with no child under it. A minimize and restore shows the shell. With `--disable-features=CalculateNativeWinOcclusion` all three checks pass on the same build. The commit that added the check, 3991ff3, failed the same way that night, so no later change caused it. Nobody can click a dark screen, so this is no bug. The check now reads the display state (`GUID_CONSOLE_DISPLAY_STATE`) and does not run while the display is off. Not checked: that the shell shows by itself once the display comes back on (waking it at night was not wanted), and the lock screen, which Chromium treats the same way.
- **Not checked.** Whether the shell's input window can be created after a tab's window, which would put it on top from the start; in every run it already existed. The lock screen was not tried.

### Tabs that cannot be seen (M2 follow-up)

The owner asked that a page nobody can see stop drawing. Measured on a busy test page: a 4 ms task every 10 ms, a canvas redrawn every frame, and a Web Worker doing the same. CPU is Chromium's own count for all of Renegade's processes (DevTools `SystemInfo.getProcessInfo`), over 10 s.

| The busy page | `main` | With this change |
|---|---|---|
| Shown | 1.06 cores, 150 frames/s | 1.03 cores, 148 frames/s |
| Shown, the window minimized | 1.03 cores, 148 frames/s, "visible" | 0.30 cores, no frames, "hidden" |
| Another tab shown | 0.29 cores, no frames, "hidden" | 0.30 cores, no frames, "hidden" |
| Never shown since start | 1.04 cores, 148 frames/s, "visible" | 0.32 cores, no frames, "hidden" |

The 0.3 cores left is the worker: hidden or not, it keeps its pace (about 100 wake-ups a second). Only freezing the page stops it.

- **Hiding a tab's window hides its page.** A tab whose native window is hidden (`SetWindowPos` with `SWP_HIDEWINDOW`) reports "hidden": Chromium stops drawing it and runs its timers at most once a second. A dedicated worker keeps running. Showing the window again shows the page within a frame.
- **`BrowserHost::was_hidden` does nothing** for a Chrome style browser: CEF leaves it unimplemented (`ChromeBrowserHostImpl::WasHidden` is `NOTIMPLEMENTED()`). It is documented for windowless rendering only. The engine called it on every placement since M1; that call is gone, and hiding works through the window alone.
- **A tab never shown stayed "visible".** Chromium ignores a hide that comes before a page was first shown (`WebContentsImpl` waits for its first "visible" before it acts on any visibility). The engine hides a tab that is not the shown one as soon as CEF creates it, so the session's other tabs at start, and tabs opened in the background, reported "visible" and ran at full speed until they were first shown. Four such tabs at start all reported "visible" for as long as the test ran.
- **What hides them.** DevTools `Page.setWebLifecycleState` with "frozen" calls `WebContents::WasHidden` directly, and freezes the page; "active" unfreezes it and leaves it hidden. The engine sends both, through `BrowserHost::execute_dev_tools_method`, when such a tab's first document starts (`on_load_start` in the main frame). Earlier is too early: sent from `on_after_created`, both arrived, but Chromium made the tab visible again afterwards. The page sees `visibilitychange`, then `freeze` and `resume`, all at once. Once the tab has been shown, hiding its window works as usual.
- **…and what shows them again (found after PR 57).** Such a tab stayed hidden when it was first shown: "hidden", no frames, a blank tab. Its window was hidden before Chromium watched it, so Chromium still counts the window as shown, and showing it changes nothing; only the DevTools call had hidden the page. Checked over DevTools with two tabs at start: the second, picked, stayed "hidden" with 0 frames a second, where without the DevTools hide it reported "visible" (as before PR 57). The engine now shows such a tab's window, hides it and shows it again the first time it shows: the page reports "visible" at 145 frames a second, and hides and shows like any tab afterwards. Checked with occlusion tracking off, since the display was off; not yet checked with it on, the display on.
- **The window that cannot be seen.** Chromium hides the shell, not the tabs, when the window is minimized or covered whole, or the display is off (above). The shell's page hears that as `visibilitychange` and tells the app (`rpc/shown`), and the engine hides every tab with it, and shows the shown tab again when the shell shows. Chromium's occlusion tracking decides; Renegade adds no rule of its own.
- **Chromium's intensive throttling works in our tabs, after one minute.** A tab left at 5 s, with a chain of 1-second timeouts, woke 38 times in its first minute in the background, then once a minute (gaps of 56 to 60 s) until the test ended at 7 minutes. So a page that has loaded gets its chained timers cut to once a minute after one minute hidden, not five. Workers, network answers and messages are not held back this way.
- **Closing while hidden.** On `main`, closing the window while it was minimized took 1.2 to 13.5 s until the process ended (eight runs; the last of Chromium's processes to go was the GPU process). With every tab hidden as well, it took 6 to 35 s in most runs. The engine now shows the shown tab again when a close starts in a hidden window, and closes half a second later: 1.2 to 1.9 s in seven runs of eight, 9.7 s in one.
- **Not checked:** the lock screen; a tab that holds picture-in-picture while the window is minimized.
## Found in M4: the address bar's list window

M4 built the first window over the tabs (D16): the address bar's list. Checked with `cef` `156.7.0+156.0.31`, a debug build, on a 150 % display.

- **Not a Views window.** A CEF Views window has no way to be shown without being activated (`WindowDelegate` has no "can activate"), and a list that took activation would take the keyboard from the address bar. The list is a **native popup** instead: `browser_host_create_browser` with a `WindowInfo` of style `WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS` (no `WS_VISIBLE`), extended style `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, `parent_window` the shell's window (for a popup, the owner), Alloy style, on the shell's context (`None`, the global one). CEF creates it hidden, and owned: Windows keeps an owned window above its owner, so it covers the shell and the tabs' child windows.
- **Placed** like a tab, from the shell's DIP: client DIP × the display's scale, plus the client area's screen origin (`GetWindowInfo`'s `rcClient`), with `SetWindowPos(HWND_TOP, …, SWP_NOACTIVATE | SWP_SHOWWINDOW)`, and `SWP_HIDEWINDOW` to hide it. Measured: the list's window landed on the address bar's left edge and one pixel below it, as wide, at 150 %.
- **Its page is the shell's**: `renegade://shell/list.html`, served because the scheme handler knows the list's browser by its identifier, like the shell's. It talks to the app like the shell (`fetch("rpc/…")`, `renegade.dispatch`).
- **The keyboard stays in the address bar**: the list's `FocusHandler::on_set_focus` refuses focus (returns 1). Typing, the arrow keys and Enter were checked through DevTools' input on the shell's page (`Input.insertText`, `Input.dispatchKeyEvent`), and a click through DevTools' input on the list's page picked its row (switched to an open tab, and the list went).
- **Not checked with the real mouse**: whether a click on the list leaves Renegade's window active and the caret in the address bar. During the check the window was behind another program, and a check must not move the user's mouse. `WS_EX_NOACTIVATE` and the refused focus should keep both; the hand check is in M4's list pull request.
- **A trap for checks**: another Renegade running with `--remote-debugging-port=9333` answers on that port, and a second one cannot take it; give each its own port.

### Found in M10: popups that take the keyboard (D146)

The top bar's popups (`Engine::create_panel`) are the list's window without `WS_EX_NOACTIVATE` and without the focus handler that refuses focus. Checked on the debug build, 150 % display, over DevTools on port 9447 (no real input; Renegade was behind another program the whole time):

- **Placed like the list.** The site card's window landed 4 DIP under the lock's bottom edge and flush with its left edge, 340 DIP wide, the height the page measured; the Shield popup 320 × 144 DIP, its page reporting the same inner size.
- **Activation works from the background, briefly.** Shown, the popup took activation (Renegade's window logged `active=0`) and its page `focus`; about 3 s later Windows gave activation back to Renegade's window (`active=1`), the page heard `blur`, and the popup closed, as for a click elsewhere. With Renegade in the foreground this should not happen (the extension popup activates the same way, M9); the real-mouse check is the owner's.
- **A hidden Alloy popup's page still reports `visible`.** `was_hidden(1)` and `SWP_HIDEWINDOW` hide the window (Win32 shows it gone) but `document.visibilityState` stays `visible`; nothing may rely on it.
- **A trap for checks:** `Page.captureScreenshot` over DevTools blurs the popup's page, which then closes it. Read its DOM with `Runtime.evaluate` alone, or capture while it is open and expect it closed afterwards.

### Background tabs frozen (D42, M4's "sleep")

Chromium's own freezing policy (`InfiniteTabsFreezing`, in the performance manager) runs in CEF's Chrome style browsers once the feature is on. Checked on the debug build with test pages that log their lifecycle events and ping a local server every 5 s, with sound not muted and occlusion tracking off (the display was off for these runs: see below).

- **What it does.** A page out of sight is frozen about 3 s after it is hidden, unless it is one of the `num_protected_tabs` pages seen last or has a reason not to be. Frozen pages wake for 5 s every minute (`unfreeze_interval`, `unfreeze_duration`: the defaults), and a page shown again is unfrozen at once.
- **The shell counts.** The shell's page is a page to the policy, and it is visible whenever a tab is. With `num_protected_tabs/2` the tab seen last froze 3 s after another tab was shown: the two protected pages were the shell and the shown tab. With 3, the tab seen last kept running (over 60 s, no freeze). Renegade passes `InfiniteTabsFreezing:num_protected_tabs/3`: the shown tab and the one seen before it, as Chrome's 2.
- **Opt-outs, checked:** a page playing a 40 Hz tone at -60 dBFS (audible to Chromium, not to people) was never frozen, without `--mute-audio` (with it, a page counts as silent and was frozen); a camera page and a WebRTC page were never frozen (M2 run, fake devices). Not checked here: Web Locks, IndexedDB locks, notifications, downloads.
- **The per-site opt-out.** `FreezingFollowsDiscardOptOut` (on by default) makes the profile's discard exceptions opt pages out of freezing. Setting `performance_tuning.tab_discarding.exceptions_with_time` on the jar's request context (a dictionary: a URL blocklist pattern to the time it was added) works at once: a page on `localhost` with `{"localhost": "0"}` pinged every ~5 s for 210 s with no freeze, while the other background pages froze. The preference is per profile, so per persona jar.
- **CPU.** The busy page (above) in the background, all of Renegade's processes, over three 30 s windows: 0.22 to 0.28 cores with the feature off (its worker), 0.09 to 0.11 cores with it on. What is left is mostly the 5 s a minute it runs at full speed.
- **The display off hides everything.** With the display off (or the window covered), Chromium's occlusion tracking hides the shell, so every tab is hidden (above) and every page but the protected ones and the opted-out ones freezes. The runs above pass `--disable-features=CalculateNativeWinOcclusion` to have a shown tab while the display is off.
- **Testing next to other sessions.** A Renegade under test died with exit code `0xFFFFFFFF`, with nothing in either log, several times: another program was ending every `renegade.exe` by name. A copy of the executable under another name was left alone.

### The shell's browsers stay on the shell (security fix)

Nothing kept the shell's browser, or the address bar's list (PR 50), on the shell's pages: no request handler refused a navigation, and no drag handler refused a drop. Checked on the debug build over DevTools (no input sent): `Page.navigate` turned the shell into a web page (`http://127.0.0.1:…/plain.html`), drawn where the browser's own controls are, free to imitate them. A link dropped on the shell would go the same way (not tried: it needs real input).

What that page could **not** do: reach the shell's RPC. A `fetch` of `renegade://shell/rpc/…` failed in the page ("Failed to fetch") with and without `mode: 'no-cors'`, and the scheme handler never ran (no refusal logged, no tab opened): `DISPLAY_ISOLATED` already stops a web page's fetches of the scheme, even in the shell's own browser. The handler's check went by browser alone, though, so it was one engine rule away from serving it.

Now both browsers refuse in `on_before_browse` any navigation whose URL is not `renegade://shell/…` (the shell through the tabs' request handler, the list through one of its own); `Page.navigate` comes back `net::ERR_ABORTED` and the page stays. And the scheme handler grants the shell's rights only to a frame whose URL is a shell page, or empty (the first load). The shell and the list load and answer as before.

### Split view: two tabs shown at once (M4)

Two tab windows can show side by side: each is placed and shown on its own (`set_bounds`, `set_visible`), and both pages report `document.visibilityState` "visible" at half the width (checked through DevTools, two `example.*` pages in a 1146 DIP page area: 574 DIP each). When the split ends, the other tab's window is hidden. Until it was found (below), its page still said "visible" and kept drawing at full speed unseen.

- **Why: resizing a hidden tab's window makes Chromium count its page visible again.** The split's end hid that window and gave it the full width in one `SetWindowPos` call. Checked over DevTools with a page counting its frames: after the split, the window was hidden (`IsWindowVisible` false) and the page said "visible" at 146 frames a second; hiding first and resizing the hidden window in a second call changed nothing; hiding with no resize at all hid it. Whether the tab had the keyboard or had been shown before made no difference. A plain tab switch never hit it because it hides without a resize.
- **The fix:** a tab's window is only hidden where it is (`SWP_NOMOVE | SWP_NOSIZE`) and takes its place and size when next shown (`win::place_child`). After the split now: the other page is hidden (and frozen soon after, D42); picked, it shows at the full width (1146 DIP) and the first hides; plain switching is unchanged. A hidden tab now keeps its last size until shown, so a page shown after the window was resized lays out again as it shows.

### Peek: Shift+click is "new window" (M4)

Confirmed live: a Shift+click on a link reaches `on_open_urlfrom_tab` with `WindowOpenDisposition::NEW_WINDOW` (the engine reports it as `PeekRequested`); Ctrl+click is still a new tab, a plain click navigates. The check clicked through the page itself (`dispatchEvent` of a `MouseEvent` with `shiftKey`, evaluated with `userGesture`): DevTools' `Input.dispatchMouseEvent` reached nothing while the window was covered on screen, even a plain click.

### M1's half-done items, checked again (M4)

- **Per-site zoom is not lost at close.** Zoomed twice (Ctrl+plus, posted to the tab's window) and closed a second later, twice: the profile's `Preferences` held the level (`partition.per_host_zoom_levels`, 1.22) once the process had ended. The M1 check ended the process by force 15 s after asking it to close; Chromium's shutdown, which writes pending preferences, took 10 to 11 s on a busy machine, so the force ended it before the write. A normal close keeps the change.
- **View page source of a `renegade://` page is blank** because Chromium never asks for it: with a line logged for every request the scheme handler gets, opening `view-source:renegade://test/` brought none (its first load did), and the page shows only Chromium's "Line wrap" box. Neither the content security policy nor `Cache-Control: no-store` changes it (each left out in turn). View source of a web page works. ⚠ Why Chromium does not load the scheme for view source is not found; DevTools (Inspect) shows these pages' sources.
- **A permission prompt does not hide with its tab.** A page asking for the location shows Chrome's prompt (a window of its own, "… wants to"); when another tab is shown, the prompt stays on screen over it, and stays until answered. It first shows when its tab is shown. Renegade's own prompts (M3) replace Chrome's.

## API names used

`SchemeRegistrar::add_custom_scheme`, `SchemeOptions::{STANDARD, SECURE, CORS_ENABLED, FETCH_ENABLED, DISPLAY_ISOLATED, LOCAL}`, `register_scheme_handler_factory`, `RequestContext::register_scheme_handler_factory`, `SchemeHandlerFactory::create`, `Request::post_data`, `PostData::elements`, `PostDataElement::bytes`, `Frame::execute_java_script`, `panel_create`, `Panel::add_child_view_at`, `Panel::remove_child_view`, `View::set_bounds`, `View::convert_point_to_screen`, `PanelDelegate`/`ViewDelegate::on_layout_changed`, `Window::add_overlay_view`, `OverlayController::{set_bounds, set_visible}`, `WindowInfo::set_as_child`, `browser_host_create_browser`, `BrowserHost::{window_handle, was_hidden}`, `WindowDelegate::{is_frameless, parent_window, initial_bounds}`, Win32 `SetWindowPos`, `ShowWindow`.
