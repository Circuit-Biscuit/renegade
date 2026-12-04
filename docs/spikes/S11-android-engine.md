# S11: The Android engine

> M13 desk spike for O4, after the owner's "Start Android now" of 2026-11-28. No code ran on a device: this compares the three candidates from their current official documentation (read November 2026; every claim links its source). What only a device can prove is marked ⚠ and listed at the end. Decision: **GeckoView** (D151).

## Result

**GeckoView.** It is the only candidate that gives Shield what it has on the desktop without building a browser engine ourselves. A built-in WebExtension (bundled, unsigned) gets a blocking `webRequest`: block, redirect, change headers, and **filter response bodies**. It also gets main-world content scripts at `document_start` in every frame, and CSS injection. `contextId` gives each persona its own cookie and storage jar. Its licence, MPL-2.0, combines with AGPL-3.0-or-later.

The costs:
- **No WebGPU on Android yet** (Mozilla's choice, not ours; rule 8, below).
- About 94 MB of engine in the arm64 app.
- A release on Mozilla's security cadence.

**Android System WebView** is the light option, and it is not enough for Shield:
- No request body, so YouTube's POST player requests cannot be replayed.
- No redirect or header change for subresources, and no response body filter. YouTube's ads stay.

**Our own Chromium** (no CEF exists on Android; WebLayer was removed) means maintaining a Chrome fork: a Linux build host, a 100 GB checkout, and every Chrome security release rebased and shipped by us.

## The comparison

| Need | System WebView | GeckoView | Own Chromium |
|---|---|---|---|
| **Shield, layer 1: block, stand-in** | `shouldInterceptRequest` answers any http(s) subresource with our own `WebResourceResponse`.<br>Not called for `blob:` or `javascript:`.<br>Sees only the first URL of a redirect chain.<br>Service workers need `ServiceWorkerClientCompat` [1][2][3] | `webRequest.onBeforeRequest` blocking: cancel, or `redirectUrl` to a stand-in [4][5] | Whatever we patch into the network stack |
| **Shield: rewrite** (tracking parameters, redirect trackers, referrer, `Sec-GPC`) | No redirect or header change for a subresource. Only a fetch by the app that replaces the request, and `WebResourceRequest` has **no body**, so POSTs cannot be replayed [2] | `redirectUrl`; `onBeforeSendHeaders` blocking changes headers, with the request body available [4][5] | Ours to patch |
| **Shield, layer 3: response bodies** (YouTube's player JSON, inline `ytInitialData`) | No filter. Only a refetch by the app, impossible for YouTube's POST `youtubei/v1/player` | `webRequest.filterResponseData` (Firefox 57, Android following desktop) [4] | Ours to patch |
| **Personas: a jar each, side by side** | `Profile`/`ProfileStore` (`MULTI_PROFILE`, androidx.webkit 1.9.0): cookies, web storage, service workers per profile, set per WebView before it loads [6][7] | `GeckoSessionSettings.Builder.contextId`: "partitions the cookie jars", cookies and localStorage per context, per session. `StorageController.clearDataForSessionContext` [8]. ⚠ IndexedDB, cache, service workers, HSTS | `StoragePartition`s |
| **Early script injection** (identity, scriptlets) | `WebViewCompat.addDocumentStartJavaScript` (`DOCUMENT_START_SCRIPT`, 1.9.0): runs "before any of the page's JavaScript" in every frame whose origin matches [7]. ⚠ about:blank and srcdoc frames | Content scripts with `run_at: document_start`, `all_frames`, `world: "MAIN"` (Firefox 128), `match_origin_as_fallback` [9]. Firefox does not inject at `document_start` into empty about:blank iframes [10] (the same gap Chromium had, S4) | Blink-level, as CEF does |
| **Cosmetic filtering** | No CSS API: a `<style>` from the document-start script, rules sent with `addWebMessageListener` [7] | A content script's `css`, or `tabs.insertCSS`/`scripting` (user-origin sheets) [9] | Ours to patch |
| **Extensions** | None | WebExtensions: `WebExtensionController.install` (Mozilla-signed, addons.mozilla.org), `installBuiltIn` for ours. The app implements the `tabs`, action and `downloads` delegates [11][12] | None without Chrome's extension system ported |
| **Web platform** (rule 8) | The device's Chromium: WebGL, WASM, WebRTC, WebGPU (Chrome 121 on Android 12+, Qualcomm and ARM GPUs [13]; WebView supports it [14]), EME through `RESOURCE_PROTECTED_MEDIA_ID` [15] | WebGL, WASM, WebRTC: Gecko's, as Firefox for Android ships them. **No WebGPU on Android**: not even in Nightly, for known security defects (bug 2077114, "[meta] Release WebGPU on Android") [16]. EME on in all GeckoView builds since 81 [17]; Widevine through Android `MediaDrm` ⚠ | Chromium's, all of it |
| **No phone-home** (rule 10) | Metrics: opt-out manifest key `android.webkit.WebView.MetricsOptOut`; crash reports are not covered by it [18]. Safe Browsing on by default; off with `android.webkit.WebView.EnableSafeBrowsing` or `WebSettingsCompat.setSafeBrowsingEnabled` [19]. The WebView provider updates itself through the Play Store, outside the app | We build the runtime: `crashHandler` is ours (nothing sent unless we send it) [20]; telemetry is Glean, which the embedding app uploads or not [21]; Safe Browsing by `ContentBlocking.Settings.Builder.safeBrowsing` [22]. ⚠ Remote Settings, captive-portal and connectivity checks: set by prefs, proven by an idle capture | What we leave in. Chrome's own services must be cut out, as D20 did for CEF |
| **Licence** (D24) | A system component: we ship none of it | MPL-2.0. §1.12 names AGPL-3.0 or later as a Secondary License; a Larger Work may combine them unless a file says "Incompatible With Secondary Licenses" [23]. The same terms as `adblock` (D4) | BSD-3-Clause [24] |
| **Size, updates** | Nothing in our app. Updated by Google; each feature is checked at run time (`WebViewFeature`) | Ours to ship from `maven.mozilla.org` [25]: `geckoview-arm64-v8a` 161 is 93.5 MB (HTTP HEAD on the Maven file). We release on Mozilla's security cadence | A Linux build host with 100 GB of disk; building for Android on Windows "is not supported" [26]. Every Chrome security release rebased by us. A WebView of our own cannot be an app's engine: its package names are fixed and it is installed as the system provider [27] |
| **Rust** | Our `.so` through JNI; `shouldInterceptRequest` calls it synchronously on WebView's worker thread | Our `.so` beside Gecko's, called from Kotlin. A verdict asked by the extension travels extension → native messaging → Kotlin → Rust, asynchronously. ⚠ the latency | Linked into the build (Chromium builds Rust with GN) |

## Why not WebView

Shield is the browser's first promise. On the desktop it rests on four powers:
1. blocking a request and answering it with a stand-in;
2. rewriting a request (a cleaner address, a redirect tracker skipped, a referrer cut to its origin, `Sec-GPC`);
3. filtering response bodies;
4. injecting scripts before the page's.

WebView gives 1 and 4. It gives no 2: a subresource cannot be redirected and its headers cannot change, except by the app fetching it in the page's place. That fetch has no request body, cookies only through `COOKIE_INTERCEPT`, and none of the browser's own caching. It also gives no 3. YouTube's ads come in the POST answer of `youtubei/v1/player` and in the page's inline `ytInitialData`. The desktop prunes both (ROADMAP, "Learned so far"). Under WebView both stay. "No ads on YouTube" would be broken on Android from the start.

## Why not our own Chromium

It would be the desktop's engine and powers, but it is a second browser project: a Chrome fork in the style of Cromite, patched in `//chrome` and `//components`. It needs a Linux build machine with 100 GB of disk (this one has about 24 GB free), and a security release every few weeks, rebased by us. WebLayer, the embedding layer that once made this smaller, was deprecated and removed from the tree [28]. M12 (our own desktop engine build) is the place to learn whether we can carry Chromium builds at all. If it shows we can, an Android Chromium can be weighed again.

## What GeckoView costs, and why we accept it

- **WebGPU (rule 8).** Rule 8 says Renegade's privacy features never take capability away. Here the engine itself lacks a capability, on one platform, for a security reason. Firefox for Android users live with the same gap today. Renegade's features take nothing more away: WebGL, WASM and WebRTC keep working at full speed. Revisit when Gecko ships WebGPU on Android (bug 2077114).
- **Size.** About 94 MB for arm64 alone; the app is split per ABI so a phone downloads one.
- **Updates.** We ship Gecko's security fixes ourselves, on Mozilla's cadence. That is the same duty the desktop has for CEF (M8, M12).
- **Chrome extensions.** These become Firefox WebExtensions from addons.mozilla.org. Most popular extensions exist in both forms. The desktop's Chrome Web Store installs (M9) do not carry over.

## The FFI layer

`crates/renegade-ffi` exposes the engine-free crates to Kotlin through **UniFFI** (`uniffi` `=0.33.0`, MPL-2.0, Mozilla's).

**Why UniFFI:**
- It generates Kotlin now and Swift for iOS later from one Rust interface (proc-macros, no separate interface file).
- Firefox for Android and iOS use it for their own Rust components (application-services), on the same GeckoView stack.
- Its generated code is the only FFI `unsafe` in the crate; ours is `#![deny(unsafe_code)]`.

Hand-written JNI (the `jni` crate) would mean `unsafe` glue and Kotlin wrappers written by us, and nothing for Swift.

The first surface, for the Android app's first slice:
- Shield's request verdicts over the default lists (block, stand-in, rewrite), stand-ins and pauses;
- pack verification and installation with roll back;
- persona creation and storage names (the `contextId`);
- the vault's open, unlock, lock and lookup, with the Android keystore as a Kotlin callback;
- the address bar's history and list.

It builds and tests on Windows without the Android SDK. The Kotlin bindings come from the built library (AGENTS.md, Commands).

## ⚠ Only on a device

- `contextId` isolation beyond cookies and localStorage: IndexedDB, the HTTP cache, service workers, HSTS. Two personas signed in to the same site side by side, as S3 did. **Seen on the emulator (M13, D154):** two personas signed in to one test page at once, each with its own cookie, localStorage and IndexedDB; a private session with a `contextId` (a burner) starts empty and leaves none of it on disk. The HTTP cache, service workers and HSTS are still ⚠.
- A built-in extension's blocking `webRequest` and `filterResponseData` in GeckoView, and the round trip extension → native messaging → Kotlin → Rust per request. If it is too slow, the filter engine can run inside the extension as WebAssembly (`adblock` builds for wasm), with Rust's verdicts for the rest.
- Main-world `document_start` scripts in about:blank, srcdoc and sandboxed frames, and in workers (O15's question on Gecko).
- An idle network capture of the app: nothing leaves (Remote Settings, captive-portal and connectivity checks, Safe Browsing off).
- Widevine and H.264/AAC through Android's own decoders.
- The installed size with GeckoView for arm64.

## Sources

1. https://developer.android.com/reference/android/webkit/WebViewClient#shouldInterceptRequest(android.webkit.WebView,%20android.webkit.WebResourceRequest)
2. https://developer.android.com/reference/android/webkit/WebResourceRequest
3. https://developer.android.com/reference/androidx/webkit/ServiceWorkerClientCompat
4. MDN browser-compat-data, `webRequest`: https://raw.githubusercontent.com/mdn/browser-compat-data/main/webextensions/api/webRequest.json
5. https://developer.mozilla.org/docs/Mozilla/Add-ons/WebExtensions/API/webRequest
6. https://developer.android.com/reference/androidx/webkit/Profile
7. https://developer.android.com/reference/androidx/webkit/WebViewCompat
8. https://mozilla.github.io/geckoview/javadoc/mozilla-central/org/mozilla/geckoview/GeckoSessionSettings.Builder.html
9. MDN browser-compat-data, `content_scripts`: https://raw.githubusercontent.com/mdn/browser-compat-data/main/webextensions/manifest/content_scripts.json
10. https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/manifest.json/content_scripts
11. https://mozilla.github.io/geckoview/javadoc/mozilla-central/org/mozilla/geckoview/WebExtensionController.html
12. https://firefox-source-docs.mozilla.org/mobile/android/geckoview/consumer/web-extensions.html
13. https://developer.chrome.com/blog/new-in-webgpu-121
14. https://groups.google.com/a/chromium.org/g/blink-dev/c/8Fy8vnSyNic
15. https://developer.android.com/reference/android/webkit/PermissionRequest
16. https://bugzilla.mozilla.org/show_bug.cgi?id=2073910
17. https://bugzilla.mozilla.org/show_bug.cgi?id=1656289
18. https://developer.android.com/develop/ui/views/layout/webapps/webview-privacy
19. https://developer.android.com/develop/ui/views/layout/webapps/managing-webview
20. https://mozilla.github.io/geckoview/javadoc/mozilla-central/org/mozilla/geckoview/GeckoRuntimeSettings.Builder.html
21. https://firefox-source-docs.mozilla.org/toolkit/components/telemetry/start/report-gecko-telemetry-in-glean.html
22. https://mozilla.github.io/geckoview/javadoc/mozilla-central/org/mozilla/geckoview/ContentBlocking.Settings.Builder.html
23. https://www.mozilla.org/en-US/MPL/2.0/ and https://www.mozilla.org/en-US/MPL/2.0/FAQ/
24. https://chromium.googlesource.com/chromium/src/+/HEAD/LICENSE
25. https://firefox-source-docs.mozilla.org/mobile/android/geckoview/consumer/geckoview-quick-start.html
26. https://chromium.googlesource.com/chromium/src/+/HEAD/docs/android_build_instructions.md
27. https://chromium.googlesource.com/chromium/src/+/HEAD/android_webview/docs/build-instructions.md
28. https://chromium.googlesource.com/chromium/src/+/c272c84deea1cd690509bdec786f03998fb54386
