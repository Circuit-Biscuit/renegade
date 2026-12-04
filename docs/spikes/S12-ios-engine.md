# S12: The iOS engine

> M13 desk spike for "iOS after Android", written without a Mac (2026-11-29). Nothing ran on a device or a simulator: this reads Apple's current documentation (November 2026; every claim links its source) and tests on Windows what can be tested there: the converter of filter rules to content rules, and the Swift bindings. What only a device can prove is marked ⚠ and listed at the end. Decision: **WKWebView, with content rule lists and a built-in web extension; iOS 18.4 and later** (D153).

## Result

**WKWebView.** It is the only engine an iOS browser may use worldwide. App Review Guideline 2.5.6: apps that browse the web "must use the appropriate WebKit framework and WebKit JavaScript", with an entitlement for another engine in the EU and Japan only [1][2]. So the question is not which engine but how much of Renegade WebKit lets through. The answer:

- **Shield, layer 1** comes in two parts:
  - **Content rule lists** (`WKContentRuleList`) block, hide, and drop cookies. WebKit compiles them once, then matches without asking us.
  - **A built-in web extension** (`WKWebExtensionController`, iOS 18.4) does the rest of layer 1 through `declarativeNetRequest`: stand-ins (redirect to a file of the extension), tracking parameters (`queryTransform`), and the referrer and `Sec-GPC` (`requestHeaders`) [3][4].
- **Scripts before the page's** (scriptlets, identity, the page agent): `WKUserScript` at document start in the page's world, or the extension's `MAIN`-world content scripts [5][6].
- **Personas**: `WKWebsiteDataStore(forIdentifier:)`, one store per persona, side by side (iOS 17) [7].
- **The vault**: the Keychain behind biometrics, the same `Keystore` callback as Android's.

The one thing iOS cannot do is **filter response bodies**. WKWebView has no interception for `http(s)` [8], and Safari's extension APIs have no `filterResponseData` and no blocking `webRequest` on iOS [4][9]. So YouTube's player answer and the page's inline `ytInitialData` cannot be pruned on the wire, as the desktop and Android do. The fallback is uBlock Origin Lite's: scriptlets in the page's world that prune the same JSON as the page reads it (`json-prune`, `set-constant`). They come from the `shield-core` pack's scriptlets (D28), so no new mechanism is needed. Whether that keeps YouTube's ads away on iOS is ⚠.

**Another engine in the EU or Japan** (Gecko, Blink) would cost a second, region-only app, holding a browser engine we maintain to Apple's security terms. Nobody has shipped one (below). Rejected.

## The comparison

| Need | WKWebView (worldwide) | Alternative engine (EU, Japan) |
|---|---|---|
| **Shield, layer 1: block** | `WKContentRuleList`, action `block`. Triggers: `url-filter` (a regular expression subset), `if-domain`/`unless-domain`, `if-top-url`/`unless-top-url`, `if-frame-url`, `load-type` (first or third party), `load-context`, `resource-type` [10]. Compiled once by `WKContentRuleListStore`, kept by WebKit, applied without calling the app | Whatever we build into the engine |
| **Shield: stand-ins** | Not in content rules (no `redirect` action [10]). The extension's `declarativeNetRequest` `redirect` to an `extensionPath` (Safari 15.4) [4] | Ours |
| **Shield: rewrite** | Content rules: `make-https`, `block-cookies` only [10]. The extension: `redirect` with `transform.queryTransform` (tracking parameters, Safari 15.4); `modifyHeaders` on request headers, standard names only (`Referer`, Safari 16.4) [4]. `Sec-GPC`: `WKWebpagePreferences.globalPrivacyControlEnabled` sends it and sets `navigator.globalPrivacyControl`, but only from iOS 27 [11]; before that, a `requestHeaders` rule ⚠ (`Sec-GPC` may count as a custom name, accepted from Safari Technology Preview 257 [4]) | Ours |
| **Shield, layer 3: response bodies** | **None.** `setURLSchemeHandler` raises for a scheme WebKit handles, "such as `https`" [8]; no public interception for http(s). No `filterResponseData`; `webRequest` blocking is "not supported" on iOS by Apple's own table [9] (MDN says 18.4 [4]: ⚠). Fallback: main-world scriptlets | Ours |
| **Scriptlets, identity, early scripts** | `WKUserScript(source:injectionTime:forMainFrameOnly:in:)`: `.atDocumentStart` runs "after the creation of the webpage's document element, but before loading any other content" [5]; `in: .page` is the page's own world, `.defaultClient` or `world(name:)` an isolated one (iOS 14) [6]. Or the extension's content scripts: `run_at: document_start`, `all_frames`, `world: "MAIN"` (Safari 18) [4]. ⚠ about:blank, srcdoc and sandboxed frames, workers (O15's question on WebKit) | Ours |
| **Cosmetic filtering** | Plain selectors: the content rule action `css-display-none` with a `selector` [10]. Procedural ones (`:has-text()`, `:upward()`): the page agent as a user script, as on the desktop | Ours |
| **Personas: a store each, side by side** | `WKWebsiteDataStore(forIdentifier: UUID)`: created if missing, persistent; `remove(forIdentifier:)`, `fetchAllDataStoreIdentifiers` (iOS 17) [7]. Burners: `nonPersistent()`. ⚠ that the store separates IndexedDB, the cache, service workers and HSTS | Ours |
| **Extensions** | `WKWebExtensionController` with `WKWebExtension(resourceBaseURL:)`: an extension from a folder or zip in the app, run in our own WKWebViews (iOS 18.4) [3]. No separate signing or review is documented [3]: ⚠. A content blocker app extension (`SFContentBlockerManager`) works only in Safari, so not for Renegade's tabs. Users' own extensions: the same controller could load them, but there is no store to install from (a later question) | Ours |
| **Vault** | The Keychain: an item with `SecAccessControlCreateWithFlags(…, kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, .biometryCurrentSet, …)`, read through `LAContext` [12] | Same |
| **Web platform** (rule 8) | The system's WebKit: WebGL 2, WASM, WebRTC (`getUserMedia` in WKWebView since iOS 14.3 [13]), and WebGPU since Safari 26 / iOS 26 [14] (⚠ in WKWebView: the post names Safari) | Ours, all of it |
| **No phone-home** (rule 10) | Safe Browsing: `WKPreferences.isFraudulentWebsiteWarningEnabled`, **on by default** [15]: Renegade turns it off. WebKit sends no telemetry of its own to the app's knowledge; ⚠ an idle capture (iCloud Private Relay's reach into WKWebView is not documented) | Ours to cut out, as D20 did for CEF |
| **Licence** (D24) | A system framework: Renegade ships none of it (WebKit is LGPL-2.1 and BSD-2 [16]) | Gecko MPL-2.0, Blink BSD-3-Clause: both combine (D151, S11) |
| **Rust** | `renegade-ffi` as a static library for `aarch64-apple-ios`, Swift bindings from UniFFI; called synchronously from Swift, never per request (WebKit matches content rules itself) | The same, plus an engine |

## What `renegade_shield`'s verdicts become

| Verdict (desktop, Android) | On iOS |
|---|---|
| `Allow` | Nothing; an exception (`@@`) is `ignore-previous-rules` after the rules it overrides |
| `Block` | Content rule `block` |
| `StandIn` | The extension: `declarativeNetRequest` `redirect` to the stand-in's file. Until then, `block` (the filter list's plain twin of a `$redirect` rule blocks, where the list has one) |
| `Rewrite { url }` (tracking parameters, redirect trackers) | The extension: `redirect` with `queryTransform.removeParams` for parameters; a redirect tracker's target is read from the address at run time, so it needs a script: `redirect` to an extension page that forwards (⚠) |
| `Rewrite { referrer }` | The extension: `modifyHeaders` `Referer` (16.4) |
| `Rewrite { gpc }` | `globalPrivacyControlEnabled` (iOS 27); before, a `requestHeaders` rule ⚠ |
| `Rewrite { cookies: false }` | Content rule `block-cookies` |
| Body filter (`filter_body`), measuring | **Cannot.** Scriptlets in the page's world instead |
| Cosmetic, plain | Content rule `css-display-none` |
| Cosmetic, procedural; scriptlets; HTML filtering (`##^`) | User scripts (the agent, the scriptlets); HTML filtering cannot (no body) |

## The converter

**Built into `adblock` already.** Brave's iOS app uses the same filter engine, and `adblock` has a `content-blocking` feature that turns a filter set into content rules (`FilterSet::into_content_blocking`), with no dependency of its own. Rule 5: we turn it on and add `Lists::content_rules` in `renegade-shield` (and `content_rule_lists` in `renegade-ffi`):

- The same lists and parsing as `Lists::compile`, with the wall loaders left out (one shared reader, `filter_set`).
- Each list of at most `limit` rules (150,000: Apple documents none; WebKit's has been 150,000 since bug 205719 [17], ⚠ on a device). An `ignore-previous-rules` reaches only rules in its own list, so every list carries all the exceptions after its share of the others.
- One fix on top of `adblock` 0.13.6: it escapes a `^` separator inside a pattern (`||privacy-center.org^*/events`) as a literal `\^`, which no address has. We replace it with WebKit's `[^a-z0-9_.%-]`.

**What it leaves out:** `$redirect` (stand-ins), `$removeparam`, `$csp`, `$generichide`, full regular expressions WebKit cannot read, rules with both `$domain` includes and excludes, procedural cosmetics, `:style()`, scriptlets, and non-ASCII rules. Also rules that name only `$ping`, `$websocket` or `$other`, though WebKit has those types: `adblock`'s converter does not know them yet (upgrade path: upstream, or our own trigger for them).

**Tested on the host** (`renegade-shield`, `content_rules_*`): what is converted and what is left out; the split with exceptions in every list; and every blocked request of every layer 1 fixture in `tests/fixtures/shield/` (about 400) is matched by a blocking rule's `url-filter`, pings excepted. The trigger's other conditions (party, type, domain) are WebKit's to check: ⚠ on a device.

**When it runs: on the phone, after the lists download, not at pack time.** The filter lists are not in packs on any platform: they come from their publishers (the `lists` pack only names them). Converting at pack time would mean the packs repository republishing EasyList and friends daily under their licences, for nothing: the Rust runs on the phone anyway. WebKit keeps a compiled list by its identifier (`WKContentRuleListStore`), so the app converts and compiles only when the lists change. ⚠ how long `compileContentRuleList` takes for 150,000 rules on a phone.

**The extension's rules** (stand-ins, `removeparam`, the referrer) need a second converter, to `declarativeNetRequest` JSON. It is left for the iOS app's own task: `adblock` has no such converter, and its output cannot be checked without WebKit's own matcher.

## The alternative engine route

Apple's entitlements (`com.apple.developer.web-browser-engine.host` and its `networking`, `webcontent` and `rendering` siblings, BrowserEngineKit, iOS 17.4 in the EU, iOS 26.2 in Japan) [2][18] cost:
- **A second app**, distributed only in the EU (or only in Japan), beside the worldwide WebKit one. The browser entitlement also needs the default-browser entitlement.
- **An engine we answer for**: at least 90% of Web Platform Tests and 80% of Test262, also with the JIT off; actively exploited bugs fixed "in a timely manner" (30 days for the simplest); a published disclosure policy; memory-safe code for all web content processing; process separation and PAC [2].
- **The engine itself**: Gecko or Blink ported to iOS. Neither Mozilla nor Google has shipped one in the EU. Mozilla said in September 2026 that an EU-only build "isn't practical" [19]; Google's Blink port is a prototype [20]. Firefox for iOS ships its blocker on WebKit's content blockers [21].

For Renegade that is a second browser project, bigger than Android's: the engine is not a library we embed but a port we would carry. It buys body filtering for EU and Japanese users only. Rejected; weigh again if Mozilla or Google ship an embeddable engine for iOS.

## The FFI layer for iOS

The Swift bindings come from the same library as Kotlin's, with the same generator (`--language swift`, AGENTS.md Commands). They generate on Windows from the host library: the interface is read from the library's metadata, not its platform. On a Mac, the app builds `renegade-ffi` for `aarch64-apple-ios` and `aarch64-apple-ios-sim` as a static library (`cargo rustc -p renegade-ffi --crate-type staticlib --target …`) into an XCFramework, with the generated `renegade_ffiFFI.h` and module map.

What iOS adds to the surface:
- `content_rule_lists`: the converter above, over the default lists.
- `persona_data_store_id`: the UUID `WKWebsiteDataStore(forIdentifier:)` takes, derived from the persona id (a version 8 UUID from its SHA-256), so nothing more is stored.
- `Keystore`'s documentation names the Keychain; the trait is unchanged.

## ⚠ Only on a device

- WebKit compiles the converter's output: every list under its limit, in reasonable time, with no rule refused; the trigger conditions block what the fixtures block.
- A built-in `WKWebExtension` loads unsigned from the app, and its `declarativeNetRequest` redirects to a stand-in, removes parameters and sets the referrer in WKWebView, not just Safari. Whether `webRequest` blocking exists on iOS 18.4 (Apple's table and MDN disagree).
- Main-world scriptlets keep YouTube's ads away without body filtering.
- `WKWebsiteDataStore(forIdentifier:)`: two personas signed in to the same site side by side; IndexedDB, cache, service workers and HSTS apart.
- Document-start scripts in about:blank, srcdoc and sandboxed frames, and in workers.
- WebGPU in WKWebView on iOS 26.
- An idle capture with Safe Browsing off: nothing leaves.

## Sources

1. App Review Guidelines, 2.5.6: https://developer.apple.com/app-store/review/guidelines/
2. https://developer.apple.com/support/alternative-browser-engines/ and https://developer.apple.com/support/alternative-browser-engines-jp/
3. https://developer.apple.com/documentation/webkit/wkwebextensioncontroller and https://developer.apple.com/documentation/webkit/wkwebextension
4. MDN browser-compat-data: https://github.com/mdn/browser-compat-data/blob/main/webextensions/api/declarativeNetRequest.json, https://github.com/mdn/browser-compat-data/blob/main/webextensions/api/webRequest.json, https://github.com/mdn/browser-compat-data/blob/main/webextensions/manifest/content_scripts.json
5. https://developer.apple.com/documentation/webkit/wkuserscriptinjectiontime/atdocumentstart
6. https://developer.apple.com/documentation/webkit/wkcontentworld
7. https://developer.apple.com/documentation/webkit/wkwebsitedatastore
8. https://developer.apple.com/documentation/webkit/wkwebviewconfiguration/seturlschemehandler(_:forurlscheme:)
9. https://developer.apple.com/documentation/safariservices/assessing-your-safari-web-extension-s-browser-compatibility
10. Creating a content blocker: https://developer.apple.com/documentation/safariservices/creating-a-content-blocker
11. https://developer.apple.com/documentation/webkit/wkwebpagepreferences
12. https://developer.apple.com/documentation/security/secaccesscontrolcreateflags
13. https://webkit.org/blog/11353/mediarecorder-api/
14. https://webkit.org/blog/17333/webkit-features-in-safari-26-0/
15. https://developer.apple.com/documentation/webkit/wkpreferences/isfraudulentwebsitewarningenabled
16. https://webkit.org/licensing-webkit/
17. https://bugs.webkit.org/show_bug.cgi?id=205719 and https://developer.apple.com/forums/thread/734111
18. https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser-engine.host
19. https://piunikaweb.com/2026/09/30/mozilla-gecko-ios-apple-eu-rules/
20. https://open-web-advocacy.org/blog/owa-2025-review/
21. https://thenextweb.com/news/firefox-ios-ad-blocker-webkit-content-blocker-dma-browser-engine
