# S3: Personas

> Milestone M0 spike. Code: [`spikes/src/s3.rs`](../../spikes/src/s3.rs), page [`spikes/src/pages/s3.html`](../../spikes/src/pages/s3.html). Run: `cargo run -- --spike=s3` from `spikes/`, twice.
> Checked on Windows 11 x64 with `cef` `156.7.0+156.0.31`, November 2026.

## Result

**Works.** One `RequestContext` per persona gives fully separate cookies, localStorage and IndexedDB on the same site at the same time; a context with a directory survives a restart; a context without one leaves nothing on disk, and two such contexts are separate from each other. Three rules have to be followed, and the planned directory layout breaks one of them.

## What was tried

A local test site signs a visitor in on first visit: it sets a persistent `HttpOnly` login cookie, a session-only cookie, and the page stores a marker in localStorage and in IndexedDB. Four browser views show that site:

| Pane | Context |
|---|---|
| alpha | `cache_path = <root>/alpha` |
| beta | `cache_path = <root>/beta` |
| burner1 | empty `cache_path` (in memory) |
| burner2 | empty `cache_path` (in memory) |

Run once on an empty profile, then again. After CEF has shut down, every file under `root_cache_path` is searched for the markers.

## What works

- **Four different sessions side by side.** Each pane's own cookie manager (`RequestContext::cookie_manager` → `CookieManager::visit_all_cookies`) holds only that pane's cookies, including the `HttpOnly` one.
- **Persistence.** On the second run alpha and beta arrive already signed in with the same session values; localStorage and IndexedDB still hold the first run's markers.
- **Burners.** On the second run both burners are signed out and start over. No directory is created for them. Their markers are not found anywhere on disk (about 3,700 files scanned, as bytes and as UTF-16), while alpha's and beta's are found in `<persona>/Local Storage/`, which shows the scan would have caught them.
- **Burners are separate from each other**: each empty-`cache_path` context is its own in-memory store, not one shared "incognito" jar.
- **Session-only cookies are not kept** across a restart (`RequestContextSettings.persist_session_cookies` is off by default). That is the normal browser behaviour.
- Works the same with **one Chrome style window per persona** (`--windows`) and with **four Alloy style views in one window** (the default).

API used: `request_context_create_context(&RequestContextSettings { cache_path, .. }, handler)`, `RequestContextHandler::on_request_context_initialized`, `browser_view_create(.., request_context, ..)`, `BrowserHost::request_context`, `RequestContext::cache_path`.

## The three rules

### 1. A persona directory must be a direct child of `root_cache_path`

With `cache_path = <root>/personas/alpha` (two levels down, which is what [ARCHITECTURE §10](../ARCHITECTURE.md#10-storage-layout) drew):

- `request_context_create_context` succeeds, `cache_path()` returns the path asked for, the directory is created, nothing is logged,
- and the context is **in memory**. The directory stays empty. After a restart alpha and beta are signed out.

A silent failure of exactly the property the feature exists for. So the engine's `root_cache_path` has to be the directory that directly contains the persona directories, and the code should check after first use that the directory is not empty. CEF's documentation says "equal to or a child directory of"; in practice it means direct child.

Found in M1: the name must not be `Default` either, **in any letter case** (Windows paths are case-insensitive). `root_cache_path` already holds Chromium's own `Default/` profile for the global context, so a persona context on `<root>/default` is a second profile on the same folder. Chromium then cannot open the password database, shows its own "Profile error occurred" dialog, and no browser is created on that context. Persona ids must stay clear of the names Chromium uses in the root (`Default`, `System Profile`, `Guest Profile`); M1's single tab context uses `tabs/`.

### 2. Wait for the context before creating a view on it

`browser_view_create` returns `None` for a context that has just been created. Pass a `RequestContextHandler` and create the view from `on_request_context_initialized`. Measured wait: 30 to 60 ms for a context with a directory (about 430 ms the very first time the directory is made), 15 to 75 ms for an in-memory one.

### 3. One Chrome style view per window

Putting four default (Chrome style) browser views into one window loads the first and rejects the rest: `Cannot add multiple Chrome style BrowserViews`. CEF's rule (`cef_runtime_style_t`): a window can host **at most one Chrome style** browser view and any number of **Alloy style** ones. The spike switches the views to Alloy with `BrowserViewDelegate::browser_runtime_style() -> RuntimeStyle::ALLOY`.

This is bigger than S3. The planned shell is one window with a UI view plus tab content views. At most one of those can be Chrome style, and Chrome extensions exist only in Chrome style. That constraint is now recorded as open question O13 for spikes S5 and S6.

## What a persona directory is

Each persona directory is a complete Chromium profile: `Network/` (cookies), `Local Storage/`, `IndexedDB/`, `Session Storage/`, `Cache/`, `Code Cache/`, and also Chromium's own `History`, `Favicons`, `Login Data`, `Web Data`, `Top Sites`, `Preferences` and more.

- A new one is about 5 MB before any browsing.
- **Chromium keeps its own `History` database per persona.** Renegade has its own history store; whether Chromium's also records visits, and how Scrub clears it, belongs to spike S8.
- On the test machine each new persona directory also received **30 MB of Chrome extensions**. They came from `Software\Google\Chrome\Extensions` in the Windows registry, where other installed programs had registered them for Chrome. CEF in Chrome style honours that list, downloads the extensions and installs them into every profile. Nobody asked for them, they can read pages, and they make every persona 35 MB. Open question O14.
- `root_cache_path` itself also holds a `Default/` profile (33 MB here, for the global context, which no pane used) and Chromium's installation-level data.

## Surprises

1. Nested persona directories fail silently (rule 1).
2. The view-creation race (rule 2).
3. The one-Chrome-style-view rule (rule 3).
4. Registry-registered Chrome extensions are installed into every persona.
5. **Console output of ordinary personas is written to disk.** With CEF's default logging, `chrome_debug.log` under `root_cache_path` contained alpha's and beta's console messages (and so their markers). The burners' messages were not logged. Set `Settings.log_severity`.
6. **Closing a window with several browsers needs care.** `WindowDelegate::can_close` is called again as each browser finishes closing; the spike asks only browsers that are not yet `is_ready_to_be_closed()`. Chromium still logs one `Observers can only be added once` line at close with several Alloy views in a window. Harmless here; the real shell needs a proper close sequence.
7. A second instance on the same `root_cache_path` does not start (see [S1](S1-window-and-view.md)).

## Not covered here

- When a burner's memory is actually released (the spec says "when its last tab closes"). Not observable from the spike; each new empty-path context is separate, so an old burner's data can never be seen by a new one.
- Moving a tab from one persona to another (M3).
- Clearing one persona's data or one site's data (S8).
- A proxy per persona.
