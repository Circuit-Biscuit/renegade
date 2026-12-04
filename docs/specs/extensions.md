# Chrome extensions

> Crates: `renegade-engine-cef`, `renegade-app`. Milestone: M9. Feasibility was tested in M0 spike [S5](../spikes/S5-extensions.md): **extensions run without Chrome's UI**, with the limits written below (D15).

## Promise

Standard Chrome extensions install and run in Renegade: from the Chrome Web Store, from a `.crx` file, or unpacked from a folder.

"Standard" means **Manifest V3**. Chromium has removed Manifest V2, so extensions that only exist in V2 form cannot run on any current Chromium, Renegade included.

## What spike S5 found

The questions this spec asked, and the answers ([findings](../spikes/S5-extensions.md)):

1. **An unpacked Manifest V3 extension loads into every persona's context** with its service worker and its content scripts: yes, through `--load-extension`. Not into burners (Chromium treats them like incognito).
2. **With Chrome's toolbar hidden:** yes, nothing depends on it.
3. **The toolbar action:** the manifest gives title, icon and popup; the current badge, popup and title can be read inside the extension's service worker over DevTools. The popup page loads in a view of ours, **but there it is its own tab**: `chrome.tabs.query({ active: true, currentWindow: true })` returns the popup, not the page. Chrome's `chrome.action.openPopup()` refuses in our windows (O16).
4. **APIs:** storage, tabs, scripting, declarativeNetRequest, runtime messaging, the options page and action all work; the rest of Chromium's extension APIs are present. APIs that draw Chrome UI (side panel, notifications, context-menu entries) need Renegade to provide that UI.
5. **A store CRX3** verifies (developer and Google signatures), unpacks, keeps its store id when the developer key is written into the manifest as `key`, and runs (tested with uBlock Origin Lite).
6. **One Chrome style view per window (O13):** extensions also run in Alloy style views except for the tab APIs; tabs become Chrome style native child windows instead (D16), where extensions see them as tabs.
7. **Extensions other programs registered for Chrome:** `--disable-extensions-except=<Renegade's folders>` keeps them out entirely.

Also found: tabs an extension opens (`chrome.tabs.create`, the options page) appear in **Chrome's own window**. Renegade sees them through `BrowserProcessHandler::default_client` and must close them and reopen the URL as its own tab (tested). Adding or removing an extension requires restarting the engine.

## Design

### Installing

- **Chrome Web Store.** The user gives a store listing's address in Settings › Extensions, clicks **Add to Renegade** in the address bar on a listing, or clicks the store's own **Add to Chrome** (D93). It downloads the package from the store's public update endpoint (the same one other Chromium browsers use), verifies the CRX3 signature and that the id matches the listing, shows the permissions, and installs on confirmation.
- **File.** Dropping a `.crx` or `.zip` on the window, or Settings › Extensions › Install from file. Same verification and prompt.
- **Unpacked.** Settings › Extensions › Load unpacked, behind the developer-mode switch.
- Installed extensions are unpacked to `profile/extensions/<id>/<version>/`, with the developer key written into `manifest.json` as `key` so the store id is kept. The engine is started with `--load-extension` and `--disable-extensions-except` listing exactly those folders, so nothing else (registry-registered extensions, Chrome's own installs) can load.
- Installing, removing, enabling or disabling an extension takes effect at the next engine start. The UI says "Restart to finish" and offers to do it with tabs restored.
- **Updates** are checked daily for extensions from the store (D87). A new version that asks for more permissions is held until the user approves.

### Running

- An enabled extension is loaded into **every persona's** request context, because in Chromium an extension belongs to a profile and each persona is one.
- Consequence (O8): an extension's own storage is per persona. An extension that signs in to a service must sign in once per persona. The Extensions page says so. Sharing one extension instance across personas is not possible on CEF.
- Per-extension setting: **run in** all personas / chosen personas / not in burners (default: not in burners).

### UI

- An **extensions tray** in the address bar holds the action buttons, with badges. Pinned ones stay visible; the rest are behind a puzzle-piece button.
- Popups open in an owned frameless window anchored to the button (a Views overlay cannot cover a tab: [ARCHITECTURE §9](../ARCHITECTURE.md#9-shell-ui-and-the-bridge)). As an Alloy browser, the popup's "current tab" is the tab the user is looking at (D88).
- Options pages, and any tab an extension opens, arrive in a window Chrome creates by itself; Renegade closes it and opens the URL as its own tab in the same persona.
- Extension context-menu entries are merged into Renegade's context menus.
- Permission prompts and host-access controls ("on click / on this site / on all sites") follow Chrome's model.

### Order of authority

Extensions are guests. They do not outrank Renegade's own protections.

- **Shield runs first and last.** A request Shield refuses never reaches an extension's rules, and an extension cannot un-block it. Extensions can block more; they cannot block less.
- **Identity protection** applies to pages, not to extensions: an extension with the right permissions sees what any extension would. The install prompt says this in plain words.
- Extensions cannot reach `renegade://` pages, the bridge or the vault.
- An extension that duplicates what Renegade does (an ad blocker, a cookie-banner clicker) gets a note at install: "Renegade already does this. Running both can break sites." The user decides.

### Honesty about extensions and privacy

Extensions are third-party code with broad access. Renegade cannot vouch for them. The Extensions page shows, for each one, what it can read and which hosts it contacted recently (from the ledger), so the user can see for themselves.

## As built

Slice 1 (the loader, D85):

- **Settings › Extensions** (D123) has one Add box: a store listing's address, or **.crx file**. The check asks in a dialog: the extension's name and version, the list of what it can do, Install and Cancel. Installed extensions are cards: a letter tile (no icon yet), name, version and where it came from, the id as the name's tooltip, What it can do behind a disclosure, Options, Remove and an on switch. A .crx file is checked and asked about before installing; **Developer mode** adds **Load unpacked**, which takes a folder's full path and loads it where it is.
- A `.crx` is checked whole, in memory, before anything is written: the CRX3 proofs, the zip archive (size, file count, every name) and the manifest (Manifest V3, name, version, permissions). It is unpacked to `profile/extensions/<id>/<version>/` with the developer key as `key`. A `__MSG_…__` name is read from the default locale.
- The engine starts with `--load-extension` and `--disable-extensions-except` naming exactly the enabled extensions' folders. A change shows **Restart Renegade to finish**; **Restart now** closes the window as the user would and starts Renegade again with the same switches, and the tabs come back. A removed extension's files go at that start.
- Slice 2 (D86): a tab an extension opens (`chrome.tabs.create`, its options page) arrives in a window Chrome makes; Renegade hides it at once, closes it at its first address, and opens that address as a new tab, shown, in the persona the extension ran in.
- Slice 3 (D87): **Add from the Chrome Web Store** takes a listing's address (or id), downloads the package through the engine's network and checks it as a `.crx` file, and also that Google's store key signed it and that its id is the listing's; then the same question as for a file. A `.crx` file Google signed counts as from the store.
- **Updates**, for extensions from the store only: at the first page start after Renegade starts, then every 24 hours while it runs, Renegade sends the store's update service one request with each store extension's id and version and the engine's Chromium version (nothing else; no cookies). A newer version is downloaded, checked the same way, unpacked beside the one in use and used from the next start (**Restart Renegade to finish** shows). One that asks for any permission or host the version in use does not is held: the extension's line says what it also asks for, with **Update to …**. **Check for updates daily** turns the check off (on by default); **Check now** asks once.
- Slice 4, first part (D88): the **extensions tray** at the end of the address bar holds each running extension's button, read from its manifest's `action` (title, icon, popup). Pinned buttons stay there; the puzzle piece shows the others too; a right-click pins or unpins one. A click opens the extension's popup under the button, sized to its page (at most 800×600), in the showing tab's persona: its "current tab" is that tab. It takes the keyboard and closes when the window is clicked again, or by itself; a web link in it opens as a tab. No tray in a burner's tab.
- Slice 4, second part (D89): each button shows its **badge** for the showing tab (at most four characters, its colour), read from the extension's service worker when a tab shows or finishes loading. A button with no popup sends `chrome.action.onClicked` to the extension with the showing tab. A worker Chromium stopped is started first, for clicks and badges alike (D116). **Options** in Settings › Extensions opens the extension's options page as a tab of the showing persona (the first one when a burner shows). Extensions' **context-menu entries** (`chrome.contextMenus`) appear in a tab's right-click menu; Chrome carries them out. Before an install or a held update, Renegade says in **plain words** what the extension will be able to do, worked out from its checked manifest's permission and host names only ("Read your browsing history", "Read and change everything on example.com"), never from the extension's own text; permissions with nothing to notice (storage, alarms) are left out, unknown ones named if their names are plain. On a Chrome Web Store listing the address bar shows **Add to Renegade**, which opens Settings › Extensions on that listing and asks there, as for a pasted address.
- D93: the store's own **Add to Chrome** leads to the same question. Chromium gives the store's pages `chrome.webstorePrivate`, Chrome's installer, which Renegade's engine refuses (`--disable-extensions-except`); the page agent replaces its install calls, once Chromium has added them, with a `store.install` message to the app (the extension's id) and answers the store `user_cancelled`. The app acts only for the top frame of a tab showing that very listing. A finished `.crx` on the downloads page (D172) opens Settings › Extensions on the same check as **Install from a .crx file** (Open never hands a `.crx` to Windows). Not covered: a link straight to a `.crx` file is taken by Chromium itself, before any download reaches Renegade; such a file is saved with **Save link as** and opened from the downloads list.
- Slice 5 (D100): **Shield goes first**, as the engine already orders it (checked live on Chromium 156, `tests/fixtures/extensions/shield-first`): Shield's check runs before an extension's `declarativeNetRequest` and `webRequest` see a request, so an `allow` rule cannot let a refused request through and a `webRequest` observer never sees it; a redirected request, a server's or an extension's, is checked again; the extension's own requests (its worker's `fetch`) are checked like a worker's, with its origin for the page. A blocking `webRequest` listener is accepted and its answer ignored (Manifest V3 outside a policy install). ⚠ Not checked: an extension's `modifyHeaders` putting back a header Shield took off.
- Slice 6: the README's **Compatibility** table lists only what was checked (uBlock Origin Lite in spike S5, the test extensions); popular extensions not checked yet are named as such, for the M9-end hand check.
- Not built yet: `chrome.permissions.request` (optional permissions asked at run time) and host-access controls, the activeTab grant a real click gives (an `onClicked` that scripts the page without host access fails), a popup or badge changed per tab after the page loaded until the next tab switch or load, updates for extensions from other update services, `.zip` files, dropping a file on the window, the per-extension "run in" choice (`--load-extension` has no per-persona form), the "Renegade already does this" note, plain-words permissions (Chrome's permission names are shown as they are), and checking the files again at each start.

## Data

As built, the list is one JSON setting, `extensions.installed` (D85), not a table: each entry has

id, name, version, enabled, source (`store`, `crx` or `unpacked`), path, permissions, hosts, update_url, installed, pinned (its button stays in the tray) and, for a held update, held (its version, path, permissions and hosts). `extensions.checkUpdates` is the update switch. The fields the spec also planned (persona_scope, updated) join it with the slices that use them.

## Acceptance

For the path S5 chose:

- A Manifest V3 fixture extension with a content script, a service worker, a toolbar popup and `chrome.storage` installs from a folder and from a `.crx`, and all four parts work.
- A `.crx` from the Chrome Web Store keeps its store id after installation.
- An extension registered for Chrome in the Windows registry is not loaded and not downloaded.
- `chrome.tabs.create` from an extension opens a Renegade tab, never a Chrome window.
- Its content script runs in tabs of two different personas, with separate storage in each.
- A request refused by Shield is still refused with an extension installed that tries to allow it.
- A tampered `.crx` is rejected.
- A compatibility list of tested popular extensions is published in the README.
