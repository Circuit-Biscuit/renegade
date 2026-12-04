# S5: Extensions

> Milestone M0 spike. Code: [`spikes/src/s5.rs`](../../spikes/src/s5.rs), fixture extensions in [`spikes/fixtures/`](../../spikes/fixtures/). Run: `cargo run -- --spike=s5 [--crx=FILE] [--except] [--adopt] [--shots]` from `spikes/`.
> Checked on Windows 11 x64 with `cef` `156.7.0+156.0.31` (Chromium 156), November 2026.

## Result

**Extensions run under Renegade's own UI.** A Manifest V3 extension's service worker, content scripts, popup, options page, storage, messaging, `chrome.scripting` and `declarativeNetRequest` all work in a CEF browser view with no Chrome toolbar, in every persona. A real Chrome Web Store package (uBlock Origin Lite) verifies, unpacks, keeps its store id and blocks ads. Extensions that other programs registered for Chrome can be shut out completely.

**Not everything fits.** Four limits, none a blocker, all with a workaround:

1. Installing an extension needs an engine restart. No runtime install route was found.
2. A popup opened in Renegade's own view thinks it is its own tab: "the current tab" is the popup, not the page.
3. Tabs an extension opens (`chrome.tabs.create`, the options page) appear in **Chrome's own window**, with Chrome's tab strip and toolbar. Renegade can catch them and move them into its own views.
4. In Alloy style views (O13), content scripts and network rules work but the tab is invisible to `chrome.tabs`.

O2 can be closed: build [extensions.md](../specs/extensions.md) on the path "extensions run without Chrome UI", with the limits above written into it.

## How the extension is loaded

CEF 156 has **no extension API of its own** any more (`cef_extension.h` is gone). In Chrome style, extensions are Chromium's own extension system. The route that works:

- `App::on_before_command_line_processing` (browser process) appends `--load-extension=<folder>[,<folder>…]`.
- The extension is then loaded into **every profile**, so into every persona's request context and into the global one, each with its own service worker and its own `chrome.storage`. Its id is derived from the folder path unless the manifest carries a `key`.
- It does **not** run in in-memory (burner) contexts: Chromium treats them like incognito, where extensions are off unless allowed. That matches the spec's default "not in burners".
- In Chrome-branded builds Google has disabled `--load-extension` since Chrome 137. In Chromium 156 it still works with no extra flag. If a later Chromium drops it, the route to watch is the `Extensions.loadUnpacked` DevTools method below.

`chrome://extensions-internals` lists every extension with its location (`COMMAND_LINE`, `COMPONENT`, `EXTERNAL_PREF_DOWNLOAD`) and disable reasons, as JSON. Useful for tests.

## The five questions

### 1. Does an unpacked Manifest V3 extension load into a persona's context, with its service worker and content scripts?

**Yes.** Fixture `ext-probe` (service worker, `document_start` content script in all frames, popup, options page, static and dynamic network rules), two personas plus a burner:

| | persona alpha | persona beta | Alloy view on alpha | burner |
|---|---|---|---|---|
| Content script ran at `document_start` | ✅ | ✅ | ✅ | ❌ (by design) |
| Message to the service worker and back | ✅ | ✅ | ✅ | |
| `chrome.storage` (separate counter per persona) | ✅ 1 | ✅ 1 | ✅ shares alpha's | |
| `chrome.scripting.executeScript` into the tab | ✅ | ✅ | ✅ | |
| Static `declarativeNetRequest` rule blocks | ✅ | ✅ | ✅ | |
| Dynamic rule added at runtime blocks | ✅ | ✅ | ✅ | |
| The tab appears in `chrome.tabs.query` | ✅ | ✅ | **❌** | |
| `declarativeNetRequest.getMatchedRules({tabId})` | ✅ | ✅ | **❌ "No tab with id"** | |

### 2. Does it still hold with Chrome's toolbar hidden?

**Yes.** A browser view's toolbar is off by default (`BrowserViewDelegate::chrome_toolbar_type` returns `UNKNOWN`/`NONE`); everything in the table above was measured that way. For comparison, `ChromeToolbarType::NORMAL` gives a real Chrome toolbar (back, forward, reload, omnibox, extensions button, profile button), but only if the app places it: `BrowserView::chrome_toolbar()` returns it as a view once the browser view is in a window, and it has to be added to the window and made visible (`set_visible(1)`) by hand. Nothing extension-related depends on it.

### 3. Can Renegade read the toolbar action and open the popup?

**Read: yes. Open: yes, with a flaw.**

- Static parts (title, icon, popup page) are in `manifest.json`.
- Dynamic parts (badge text set by the extension, current popup, title): a page's DevTools session can see every target in the browser, including each extension's service worker (`Target.getTargets`), attach to it (`Target.attachToTarget` with `flatten`) and evaluate `chrome.action.getBadgeText({})`, `getPopup`, `getTitle` there. Read back `"42"`, the popup URL and the title. There is no change event: Renegade would poll, or wrap `chrome.action.set*` in the worker.
- The popup page (`chrome-extension://<id>/popup.html`) loads in a browser view of our own, Alloy or Chrome style, on the persona's request context. All APIs work there, including storage, the badge and a connection to the service worker.
- **Flaw:** in our view the popup is a tab of its own. `chrome.tabs.query({active: true, currentWindow: true})` and `chrome.tabs.getCurrent()` return the popup itself, not the page the user was looking at. Popups that act on "this site" (very common) would act on themselves. Chrome's real popup does not have this problem, and the extension's own `chrome.action.openPopup()` refuses in a CEF view window ("Browser window has no toolbar", even with Chrome's toolbar placed; without focus: "Cannot show popup for an inactive window").
- **Corrected in M9 (D88):** in an **Alloy** popup window of the app's (an owned frameless window on the persona's context), `tabs.query({ active: true, currentWindow: true })` answers the tab the user is looking at; only `tabs.getCurrent()` answers the popup. The flaw above is the Chrome style popup's.
- Workable answers for M9: show Chrome's own toolbar strip only for the extensions button (its menu opens real popups; not clicked in this spike because that would mean moving the user's mouse), or accept the flaw and list affected extensions. Open question O16.

### 4. Which APIs work?

The ones the spec names, all exercised and working: `chrome.storage`, `chrome.tabs` (query, create), `chrome.scripting`, `chrome.declarativeNetRequest` (static, dynamic, matched rules), `chrome.runtime` messaging and ports, `chrome.runtime.openOptionsPage`, `chrome.action`.

Present (namespace exists when the permission is asked for), not exercised: `alarms`, `bookmarks`, `contextMenus`, `cookies`, `debugger`, `downloads`, `fontSettings`, `history`, `idle`, `management`, `notifications`, `offscreen`, `permissions`, `privacy`, `proxy`, `search`, `sessions`, `sidePanel`, `system`, `tabGroups`, `topSites`, `webNavigation`, `webRequest`, `windows`. Missing: `userScripts` (needs the user to switch on developer mode, as in Chrome). This is Chromium's full extension system, so there is no CEF-specific "supported APIs" list to check; the old `chrome://extensions-support` page belonged to the removed Alloy runtime.

APIs that show something in Chrome's UI (`sidePanel`, `contextMenus` entries, `notifications`, `tabGroups`) need Renegade to provide that UI or accept that they do nothing visible. Not tested.

### 5. Does a store-packaged CRX3 install after we verify and unpack it ourselves?

**Yes.** Tested with uBlock Origin Lite (`ddkjiahejlhfcafbddmgiahcphecmpfh`, 9.1 MB) fetched from the Chrome Web Store's public update endpoint (`clients2.google.com/service/update2/crx?response=redirect&acceptformat=crx3&prodversion=…&x=id%3D…%26uc`).

- Parsed the CRX3 header (a small protobuf reader), and verified every proof against `"CRX3 SignedData\0" + length + signed header + archive` with `ring`: 2 RSA proofs (the developer's and Google's publisher key) and 1 ECDSA proof, all valid. The id from the signed header matches `sha256(developer key)[0..16]` in Chrome's a–p alphabet.
- A copy with one byte changed in the archive was rejected (bad RSA signature).
- Unzipped the archive with the system `tar`, wrote the developer key into `manifest.json` as `"key"`, and passed the folder to `--load-extension`. It loaded with **its store id** in all personas and in the Alloy view, and refused `pagead2.googlesyndication.com/pagead/js/adsbygoogle.js`; the burner, without the extension, reached it.

Unpacked like this, the extension is not checked by Chrome's content verification (`_metadata/verified_contents.json` is ignored for command-line extensions). Renegade's own verification at install time replaces it; checking files again at each start would be Renegade's job.

## The two questions S3 added

### 6. One Chrome style view per window (O13)

Extensions are not tied to Chrome style: content scripts, messaging, `chrome.scripting` and network rules also work in Alloy style views (table above). What Alloy loses is the tab's identity in the tab APIs. So:

- **Alloy tab views** keep every page-side extension feature; extensions that manage tabs (`tabs.query`, tab-scoped rule feedback, per-tab state) see nothing.
- **Chrome style tab views** are fully visible to extensions, each as a one-tab window of type `popup`. How several Chrome style views share one Renegade window is tested in [S6](S6-shell-ui.md).

### 7. Extensions other programs registered for Chrome (O14)

Without configuration, Chrome style CEF reads `Software\Google\Chrome\Extensions` in the registry, downloads what is listed there from the Chrome Web Store, installs it into every persona **disabled** (`DISABLE_EXTERNAL_EXTENSION`), and shows an "Action required" chip in Chrome's toolbar. So it is not code running in pages, but it is a network request to Google and about 30 MB per persona.

**Fix:** `--disable-extensions-except=<the folders Renegade loads>`. With it, the registry extensions are not downloaded, nothing is written to any persona's `Extensions/` folder, the registry loader does not even run, the chip is gone, and the listed extensions work normally. Component extensions (the PDF viewer) stay. This fits the spec's plan of keeping every installed extension unpacked in Renegade's own folder.

## Other findings

- **Tabs opened by extensions go to Chrome's own window.** `chrome.tabs.create` and `chrome.runtime.openOptionsPage` opened a full Chrome window (tab strip, omnibox, extensions and profile buttons), because a CEF view counts as a `popup` window and Chrome puts new tabs in a `normal` one. `LifeSpanHandler::on_before_popup` is **not** called. They become visible to the app only through `BrowserProcessHandler::default_client`: return a client, and `on_after_created` fires for those browsers (`browser_view_get_for_browser` is `None` for them). Without a default client they are unmanaged and keep the process from exiting. The spike's `--adopt` closes each one after its first load and reopens its URL in a view of ours on the same request context; that works. Renegade must do this for every such browser (O16).
- **No runtime install.** `Extensions.loadUnpacked` exists in DevTools but answers "Method not available" on a page session, and `Target.attachToBrowserTarget` answers "Not allowed" (CEF does not expose the browser target). So adding or removing an extension means restarting the engine. Not tried: Chrome's own install flow from the Web Store page, which would install outside Renegade's folder and be blocked by `--disable-extensions-except` anyway.
- **A page's DevTools session sees every target in the browser**, all personas included: pages, extension service workers, Chrome's internal `browser_ui` pages. Renegade's own use is fine; it means the DevTools channel must never be reachable by page content.
- The extension's service worker console does not reach `DisplayHandler::on_console_message`. The fixture reports to a local server instead.

## API names used

`App::on_before_command_line_processing`, `CommandLine::append_switch_with_value("load-extension" | "disable-extensions-except")`, `BrowserProcessHandler::default_client`, `LifeSpanHandler::on_after_created`, `browser_view_get_for_browser`, `BrowserViewDelegate::chrome_toolbar_type`, `BrowserView::chrome_toolbar`, `Panel::add_child_view_at`, `View::set_visible`, DevTools `Target.getTargets`, `Target.attachToTarget`, `Runtime.evaluate` (in a worker session), `Extensions.loadUnpacked`, `Target.attachToBrowserTarget`.

## How the pictures were taken

Pictures of whole windows (to see Chrome's toolbar and Chrome's own windows) use Windows Graphics Capture on the window handle, which captures that window only. `PrintWindow` returns the frame but not Chromium's content; copying from the screen was tried once and dropped because it captures whatever covers the window. Windows that are completely covered stop painting, so picture runs (`--shots`) add `CalculateNativeWinOcclusion` to `--disable-features`.
