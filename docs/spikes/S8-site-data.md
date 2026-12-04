# S8: Site data

> Milestone M0 spike. Code: [`spikes/src/s8.rs`](../../spikes/src/s8.rs), page [`spikes/src/pages/s8.html`](../../spikes/src/pages/s8.html). Run: `cargo run -- --spike=s8 [--no-history]` from `spikes/`.
> Checked on Windows 11 x64 with `cef` `156.7.0+156.0.31` (Chromium 156), November 2026.

## Result

**Scrub works per origin and per persona, except the HTTP cache.**

- Storage sizes per origin, clearing one origin's storage, and clearing one origin's cookies all work through DevTools, and touch nothing else: not the persona's other sites, not the same site in another persona.
- **O5 is answered "no":** a synthetic `Clear-Site-Data: "cache"` answer has **no effect**, whether it comes from a CEF stand-in or from DevTools `Fetch.fulfillRequest`. Only a real network response carrying the header clears one site's cache. What remains is clearing the whole persona's HTTP cache.
- Chromium keeps its own browsing history inside each persona's directory, and switching that off through the preference API failed.

## Setup

Persona alpha stores on two sites, A (`http://127.0.0.1:…`) and B (`http://localhost:…`); persona beta stores on site A. "Everything" means: `localStorage`, an IndexedDB record (200 KB), a Cache Storage entry (300 KB), a script-visible cookie, an `HttpOnly` cookie set by the server, a service worker, and a cacheable script (`Cache-Control: max-age=3600`). The server counts every request for that script that reaches it, per site.

## Sizes

`Storage.getUsageAndQuota({ origin })` on the tab's DevTools session:

| | total | non-zero parts |
|---|---|---|
| Site A, after storing | 311,561 bytes | IndexedDB 10,976 · Cache Storage 300,544 · service workers 41 |
| Site A, after clearing | 738 bytes | IndexedDB 738 (an empty database the check itself reopened) |

The 200 KB IndexedDB value is stored compressed (11 KB). `localStorage` does not appear in the breakdown. The **HTTP cache has no per-site size**: the storage manager can show it only per persona.

## Clearing one origin's storage (the "Dev refresh" preset)

`Storage.clearDataForOrigin({ origin: A, storageTypes: "local_storage,indexeddb,cache_storage,service_workers" })`:

| | localStorage | IndexedDB | Cache Storage | service worker | cookies |
|---|---|---|---|---|---|
| alpha, site A | gone | gone | gone | gone | **kept** (both) |
| alpha, site B | kept | kept | kept | kept | kept |
| beta, site A | kept | kept | kept | kept | kept |

## Clearing one origin's cookies (the "Sign out" preset)

`Storage.clearDataForOrigin({ origin: A, storageTypes: "cookies" })`: both of A's cookies are gone (the script sees none, the server receives none), including the `HttpOnly` one; A's storage and B's cookies are untouched.

Not tested: how far "origin" reaches for cookies set on a parent domain (`Domain=.example.com`). Scrub's "this site" (registrable domain and subdomains) will need a call per origin, or `CookieManager::delete_cookies(url, name)` for the domain cookies.

## The HTTP cache for one site (O5)

| Way | Clears site A? | Clears site B? |
|---|---|---|
| 1. The real server answers a request with `Clear-Site-Data: "cache"` | **yes** | no |
| 2. A CEF stand-in (`ResourceHandler`) answers with that header | no | no |
| 3. DevTools `Fetch.fulfillRequest` answers with that header | no | no |
| 4. `RequestContext::clear_http_cache` | yes | yes (the whole persona) |
| 5. DevTools `Network.clearBrowserCache` | yes | yes (the whole persona) |

So Chromium honours `Clear-Site-Data` only on responses that come from its network stack, and scoped to the one site, exactly as specified; it ignores the header on responses made up by the embedder, which is the same wall [S2](S2-network-control.md) hit for response headers. Ways that remain for "this site's cache":

- **Clear the persona's whole HTTP cache** (`clear_http_cache`): one call, costs every other site's cache in that persona. Honest enough if the panel says so.
- Reload the site bypassing the cache and keep the cache disabled for its tabs until then (`Network.setCacheDisabled`): fixes what the user sees without deleting anything.
- A fetch-and-replay handler (S2) cannot help, because its response is also embedder-made.

O5 can be closed with "per site: not possible on stock CEF; per persona: yes".

## Chromium's own history

Each persona directory holds Chromium's `History` database, and it records every visit (`/s8.html` appeared 8 times after one run). Renegade keeps its own history ([tabs-and-omnibox.md](../specs/tabs-and-omnibox.md)), so this is a second, hidden copy that Scrub and "Forget site" must also clear.

The preference that should stop it, `history.saving_disabled`, is known to each persona's context (`has_preference` and `can_set_preference` are both true), but `RequestContext::set_preference` returned false with no error message and the value stayed false; the history file was still written. Not resolved here: open question O17. Fallbacks: DevTools has no history domain; deleting the file at shutdown, or a Chromium build flag in M12.

## Found in M4: a site's cookies

Checked with `cef` `156.7.0+156.0.31`, a debug build, on `tests/scrub/` served locally and reached as `www.scrub.test` (`--host-resolver-rules`, and `--unsafely-treat-insecure-origin-as-secure` so that it may register a service worker). The page set a cookie for its host and one for its parent domain (`domain=scrub.test`). Commands sent through the tab's own DevTools session (`BrowserHost::send_dev_tools_message`), which reaches the tab's persona:

| Command | Host cookie | Parent-domain cookie | Storage, service worker |
|---|---|---|---|
| `Storage.clearDataForOrigin`, the page's origin, `local_storage,indexeddb,cache_storage,service_workers,…` | kept | kept | gone |
| `Storage.clearDataForOrigin`, the page's origin, `cookies` | gone | **kept** | kept |
| `Storage.getCookies`, then `Network.deleteCookies` (name, domain, path) for each of the site's | gone | gone | kept |

So clearing an origin's cookies leaves those of its parent domain, which belong to the site too; Scrub lists the persona's cookies and deletes the site's one by one. `Network.deleteCookies` needs no `Network.enable`.
## Found in M4: Chromium's own history

Checked with `cef` `156.7.0+156.0.31`, a debug build, two fresh profiles. The tabs' context set `history.saving_disabled` to true with the engine's `set_preference` (whose `error` out-parameter is never empty: the binding passes an empty string as a null pointer, and CEF refuses that before it looks at the preference, found in M1). Two pages were opened in a tab, then Renegade was closed.

| | `engine/tabs/History`: `urls` | `visits` |
|---|---|---|
| With the preference | none | 0 |
| Without it (the same build, the line taken out) | the welcome page, `example.org` (2), `iana.org/domains` | 4 |

So the preference works; S8's failure came from the empty `error` string. O17 is settled: D50. The shell's own profile (`engine/Default`) still records the shell's page, once: no web page loads there.

## Found in M2: bounce tracking

Checked with `cef` `156.7.0+156.0.31`, a debug build on the test profile, for M2's tracking protection (shield.md: sites that only ever redirect get their storage cleared). Chromium's own mitigation for it is DIPS ("bounce tracking mitigations", BTM): it records the sites a tab passed through without the user interacting with them, and deletes their storage after a grace period.

- **It runs, half.** The tabs' profile has its database (`engine/tabs/DIPS`), and it records the user's activations on sites. Its timer fires.
- **It records no bounce.** A tab went through a site that set a cookie and redirected on: by a server redirect (`302`, with `Set-Cookie`), and by a page's script (`document.cookie`, then `location.replace`), under `.test` names and under ordinary `.com` names (both mapped to a local server), with the feature's parameters set from the command line (`--enable-features=DIPS:triggering_action/stateful_bounce/grace_period/1s/timer_delay/2s`), and with the redirect chain ended by a later navigation. The bouncing site kept its cookie, and the database held no bounce for it.
- **DevTools' `Storage.runBounceTrackingMitigations`** never answered (30 seconds).
- **Why** was not found: perhaps a part of Chrome's browser layer that CEF's tabs leave out. Not checked further (the 45-minute limit of that night).

So Chromium's mitigation protects nothing here, and Renegade's own comes in M3 (D34).

## API names used

DevTools `Storage.getUsageAndQuota`, `Storage.clearDataForOrigin`, `Network.clearBrowserCache`, `Fetch.enable`, `Fetch.fulfillRequest`; `RequestContext::clear_http_cache` with a `CompletionCallback`; `RequestContext::{has_preference, can_set_preference, set_preference, preference}`; `ResourceRequestHandler::resource_handler` for the stand-in.
