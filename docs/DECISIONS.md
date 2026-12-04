# Decisions

One file, newest decisions appended. Each entry: what was decided, why, and what would make us revisit it. **Open questions** at the bottom are owed an answer; whoever resolves one moves it up into a numbered decision.

Do not relitigate a decision in a pull request. If you think one is wrong, add an entry that supersedes it and say what changed.

---

## Decided

### D1. The name is Renegade
Chosen by the owner on 2026-11-22. A renegade refuses rules it never agreed to, which is what this browser does with the rules ad-tech wrote for the web. It is also the ruthless, get-it-done path in the Mass Effect games, the same universe as the Krogan the owner used to describe the ad blocker.

A web search found no existing browser with this name (November 2026). No trademark search has been done.

All workspace crates are `renegade-<something>`; the binary is named `renegade`. No crate named exactly `renegade` exists on crates.io, but unrelated crates with the prefix do (`renegade-sdk`, `renegade-ml`). Our crates are not published, so this only matters if one of those ever enters our dependency tree: check before adding a crate whose name could clash.

History: for its first few hours the project's working name was Goblin. Nothing was released under it.

### D2. Chromium through CEF for desktop; Rust for everything we write
Reasoning and the option table are in [ARCHITECTURE.md §2](ARCHITECTURE.md#2-the-engine-decision). Short version: the feature list (YouTube, WebGPU, Chrome extensions, response rewriting, per-tab storage) needs Chromium with deep hooks, and CEF provides that with a maintained Rust binding.

**Go / no-go at the end of M0 (November 2026): GO.** All eight engine spikes ran against `cef` `156.7.0+156.0.31` on Windows. Evidence, per requirement in [ARCHITECTURE §2](ARCHITECTURE.md#2-the-engine-decision):

- *Every real site works:* it is Chromium 156. Exception: video served only as H.264/AAC (Vimeo, Twitch, Instagram) does not play on the stock build ([S7](spikes/S7-media.md)); that is a build flag, fixed by our own build (M12, O3), not a reason to leave CEF.
- *WebGPU, WebGL, WASM:* hardware accelerated ([S1](spikes/S1-window-and-view.md)).
- *Chrome extensions:* Manifest V3 extensions run without Chrome's UI, in every persona, including a store-signed CRX ([S5](spikes/S5-extensions.md)). Limits: popups' "current tab", tabs Chrome opens itself, restart to install (O16).
- *Deep hooks:* blocking, stand-ins, body rewriting, cookie control, per-persona storage, document-start scripts, engine-level identity overrides, per-origin storage clearing ([S2](spikes/S2-network-control.md), [S3](spikes/S3-personas.md), [S4](spikes/S4-injection-and-overrides.md), [S8](spikes/S8-site-data.md)). Limits: response headers (O12), worker identity (O15), one site's HTTP cache (D17).
- *Our own UI around it:* the shell, the bridge and the privilege rule work; tabs must be native child windows rather than views (D16, [S6](spikes/S6-shell-ui.md)).

Nothing found needs a Chromium fork. Each limit has a workaround or is a known cost of a stock build that M12 removes. The things to watch: `--load-extension` is gone from Google's branded Chrome and could disappear from Chromium; native child windows inside a Views window need focus and close handling that M1 must prove early.

**Revisit if** Chromium drops `--load-extension` with no other way to load unpacked extensions, or native child tab windows cannot be made to behave (focus, input, overlays) in M1. The fallback is a Chromium fork with Rust components, which costs a C++ build pipeline but removes every embedding limit. Servo becomes a second engine when it can run the top sites; the engine trait keeps that door open.

### D3. The shell UI is web content, with no JavaScript build step
The tab sidebar, address bar, panels and settings are HTML, CSS and plain ES modules served from `renegade://shell`, rendered by the engine we already ship. No second UI toolkit, no Node toolchain, no bundler. Web Components for structure.

**Revisit if** the UI grows past what plain modules can keep tidy. Then add a build step deliberately and record it here.

### D4. Reuse the open blocking stack
- Network and cosmetic filtering: Brave's [`adblock`](https://crates.io/crates/adblock) crate (MPL-2.0), which parses EasyList/uBlock Origin syntax, scriptlet injections and redirects.
- Lists: EasyList, EasyPrivacy, uBlock Origin lists, AdGuard lists, and Pi-hole style host lists (StevenBlack, OISD, HaGeZi).
- Scriptlets and surrogates: uBlock Origin's resource library.
- Cookie banners: DuckDuckGo's `autoconsent` rules (MPL-2.0), with Consent-O-Matic rules as a second source.
- Skip segments: the SponsorBlock API.

We write the parts nobody else has: the verifier, the ladder, native response rewriting, recipes, and the AI layers.

### D5. Recipes are declarative; AI never writes executable code
A recipe is data in a fixed vocabulary (filter rules, JSON prune paths, steps like *click*, *remove*, *unlock scroll*). AI output is parsed into that vocabulary and validated. Raw JavaScript is allowed only in signed built-in packs and in recipes a user writes by hand after switching on developer mode.

Why: a page can try to talk the model into attacking the user. With a vocabulary that has no network and no cross-site operation, the worst a poisoned recipe can do is break the site it came from.

### D6. A persona is a storage jar and a fictional identity, together
Multi-account-per-tab and identity protection are one feature. Each persona has its own cookies and storage (so it can be logged in as a different account) and its own fictional identity and fingerprint (so sites cannot link personas to each other). A tab belongs to exactly one persona; a new tab inherits the persona of the tab that was last active.

### D7. SQLite for local data
`rusqlite` with the bundled SQLite. Two files: `renegade.db` and `vault.db`. No server, no ORM, numbered SQL migrations.

### D8. AI is local-first and speaks one protocol first
The default path is a local model through Ollama, installed and managed for the user. The first and main client speaks the OpenAI-compatible HTTP API, because Ollama, LM Studio, llama.cpp, vLLM and most cloud providers all expose it. Native adapters for providers whose compatible endpoint falls short (structured output, vision) are added only when a feature needs them.

Model names are data (the `models` pack), never constants in code. They go stale within months.

### D9. Updates: versioned directories, per-file binary patches, signed manifests
Each version lives in its own directory. An update builds the next version's directory from the current one: unchanged files are linked, changed files are patched (zstd with the old file as dictionary), missing patches fall back to a compressed full file, and if all else fails the full installer. The manifest is signed with Ed25519. A small launcher picks the version to run and rolls back after repeated crashes. Details in [specs/updater.md](specs/updater.md).

Content-defined chunking was considered and deferred: per-file patches capture almost all of the saving with a fraction of the machinery.

### D10. Self-signed code signing for now
Windows binaries are signed with a self-signed certificate created by `scripts/new-signing-keys.ps1`. This does not silence SmartScreen; it gives every build a consistent signer that the updater can pin. macOS builds are ad-hoc signed. A purchased certificate and notarisation come later and replace only the certificate, not the process.

The update-manifest key (Ed25519) is separate from the code-signing certificate and is the real trust anchor for updates.

### D11. Packs live outside the app repository
Site-specific data ships as signed packs from separate repositories so a fix reaches users in minutes without a release.

### D12. No telemetry, ever
No analytics, crash upload, usage ping or install counter. [ARCHITECTURE.md §12](ARCHITECTURE.md#12-what-renegade-itself-sends-over-the-network) lists every connection the app makes; adding one means updating that table in the same change.

### D13. Identity lies are stable per persona and per site
Random values on every read make a browser *more* recognisable and break sites that remember devices. So each persona shows each site a consistent, plausible device, derived from `HMAC(persona seed, site)`. Different sites see different devices; different personas see different devices; the same persona on the same site looks the same tomorrow. The fun part (character names, fictional places) is used where a human-readable answer is expected. Burner personas get a fresh seed each time.

### D14. The only ad is ours, in Settings, and off unless allowed
> Superseded by D152 (2026-11-28): there is no house ad.

One slot next to the logo in Settings, showing a static link to our own site. Asked once at first run, default off, switchable at any time from the slot itself and from Settings. It is bundled data: no network request, no click tracking.

### D15. Extensions: Chromium's own system, loaded from Renegade's folder only
Settles O2 and O14 (spike [S5](spikes/S5-extensions.md)). Extensions are unpacked by Renegade into `profile/extensions/<id>/<version>/` after it has verified the CRX3 signatures, with the developer key written into the manifest so the store id is kept. The engine starts with `--load-extension` and `--disable-extensions-except` listing exactly those folders: nothing else loads, including extensions other programs registered for Chrome. Changes take effect at the next engine start. They run in every persona, not in burners.

**Revisit if** Chromium removes `--load-extension`, or a runtime install route appears (the DevTools `Extensions.loadUnpacked` method exists but CEF does not expose the browser target it needs).

### D16. Tabs are Chrome style browsers in native child windows; the shell is Views
Settles O13 (spikes [S3](spikes/S3-personas.md), [S5](spikes/S5-extensions.md), [S6](spikes/S6-shell-ui.md)). A CEF Views window accepts one Chrome style browser view in its whole life, and only before any Alloy style view; Alloy style tabs lose the extension tab APIs. Native child windows have neither limit: several Chrome style browsers live in one window and are shown and hidden at will. So the window and the shell are CEF Views (the shell an Alloy view on its own context), every tab is a Chrome style native child window on its persona's context, and anything that must cover a tab (address bar list, persona switcher, extension popups) is an owned frameless window.

**Revisit if** keyboard focus, input or accessibility between Views and native child windows cannot be made right in M1; the fallback is Alloy style tab views, accepting that tab-managing extensions break.

### D17. Scrub clears the HTTP cache per persona, not per site
Settles O5 (spike [S8](spikes/S8-site-data.md)). Chromium honours `Clear-Site-Data: "cache"` only on real network responses; answers made by Renegade or by DevTools are ignored, and the engine offers no per-site cache API. Storage, cookies and service workers are still cleared per origin. For the cache, Scrub reloads the site bypassing it, and the full option clears the persona's whole cache and says so.

**Revisit if** our own engine build (M12) adds a per-site cache clear.

### D18. Settings pages are public `renegade://` hosts whose RPC answers only their own page
Refines ARCHITECTURE §9 (M1). `renegade://settings` and `renegade://welcome` show in ordinary tabs, so the tab context gets handlers for them, like `newtab` and `test`. Their RPC reads and changes settings, so it answers only a request whose frame is the top frame of a tab showing that same page, judged by the frame's committed URL as the engine reports it. Web pages cannot reach the scheme at all (`DISPLAY_ISOLATED`); the rule keeps out Renegade's other pages too (a form posting from `renegade://test` gets 403), and their content policy forbids framing. The shell keeps its own host and RPC on the shell's context alone.

Rejected: showing settings in a tab created on the shell's context (a web page loaded into it later would share the shell's context); a settings panel inside the shell page (no `renegade://settings` URL, and a second UI to keep).

**Revisit if** a settings page ever shows content it did not ship with (a URL parameter, page data), or once persona contexts multiply: then serve settings from a context of their own.

### D19. The engine's own in-tab UI for find, dialogs, permission prompts and printing
M1. Chrome style tabs bring Chrome's find bar, its JavaScript and beforeunload dialogs, its permission bubbles, the file chooser and the print preview, and all of them work in our native child windows, attached to the tab ([S6, Everyday basics](spikes/S6-shell-ui.md#everyday-basics-m1-fourth-slice)). Renegade uses them, reached through its own shortcuts so that they also work while the address bar has the keyboard, and adds shell UI only where Chrome's would need a toolbar we do not have: the downloads list and the zoom indicator.

Rejected: a find bar in the shell (a second find UI over CEF's find API, with its match counting to rebuild); Renegade's own dialogs now.

**Revisit if** Chrome's UI stops working in a native child window, or a feature has to stand between the page and the user: permission prompts with fictional answers come in M3 through `PermissionHandler` (S4).

### D20. Chromium's own traffic is switched off from outside, without patching the engine
M1. Switches, features and preferences stop every request the stock engine makes by itself (ARCHITECTURE §12, `quiet.rs`). `--disable-component-update` alone leaves some components registered (the on-device AI model manifest kept updating), so the component updater is also pointed at a closed port on the same machine: whatever registers, its checks never leave the computer. Since D150 that switch is gone, so every component registers and the CRLSet on disk loads; the closed port alone keeps their checks on the computer. Chromium's automatic Secure DNS stays, behind Settings › Privacy › Secure DNS: it encrypts lookups to the server Windows already uses. Proxy auto-detection stays as Windows is set.

Rejected: a patched engine now (M12's job); blocking hosts in the request pipeline (Chromium's own requests may not pass through it, and a list of Google hosts is a moving target); turning Secure DNS off by default (lookups would leave in clear text, even where Windows encrypts its own).

**Revisit if** an idle capture shows anything new after a CEF update, or with M12, which can remove the endpoints at build time.

### D21. The sandboxed form: CEF's bootstrap as `renegade.exe`, the app as `renegade.dll`
M1, from S1. On Windows CEF's sandbox needs the program as a DLL that CEF's bootstrap executable loads in every process. `renegade-app` is a library: its plain executable (`cargo run`) runs without the sandbox for development; `crates/renegade-sandboxed` builds `renegade.dll` with the `sandbox` feature and exports the app's `RunWinMain`, and `scripts/build-sandboxed.ps1` puts CEF's `bootstrap.exe` beside it as `renegade.exe`. That crate is a workspace of its own (excluded from the root one), so the feature never reaches the plain build or its tests (a plain executable built with it refuses to start). Checked: renderers run at Lockdown with Untrusted integrity, the GPU process Limited at Low, the storage service Lockdown; the network service is not sandboxed, Chromium's default on Windows; GPU acceleration stays (the bootstrap carries its own manifest).

Rejected: one crate with both crate types (feature unification would put the sandbox into the plain executable, and the two outputs would share a `.pdb` name); the sandboxed form for development too (every change would need the DLL rebuilt and the bootstrap copied).

**Revisit if** CEF changes how its bootstrap finds the DLL, or the updater's launcher (M8) takes over from `bootstrap.exe`. Code signing must cover both files.

### D22. The app's own downloads go through the engine's network
M2. Filter lists, and later packs, are downloaded with CEF's URL request on the shell's request context (`Engine::fetch`, then the `Fetched` event), not with an HTTP library of our own. They get the same DNS (Secure DNS included), proxy settings and certificate checks as pages; they carry no cookies or credentials; they never pass station 2, which hangs on the tabs' context; and no HTTP or TLS crate joins the build. Every caller is a row in ARCHITECTURE §12.

Rejected: `ureq` or `reqwest` with rustls (a second network stack beside Chromium's, with its own DNS and proxy handling, and more dependencies); a hidden tab (station 2 and the tabs' cookies would see the downloads).

**Revisit if** something must download while the engine is not running: the updater's launcher (M8).

### D23. Fixtures hold a page's requests and the rules that decide them; the page itself stays on the owner's computer
M2. The Report button saves, in `<profile>/reports/`, the page's address, every request it made with Shield's verdict, the user's note and the page's live DOM; nothing is uploaded. The `fixture` tool turns a report into `tests/fixtures/shield/<name>/`: the requests, with their queries dropped wherever no rule needs them, and the lines of the filter lists that decide them, credited to their lists. The page's HTML is not copied: it is someone else's work, and a signed-in page is about the user. A test that needs markup gets the few elements it needs, written by hand on `.example` hosts. The copied rules stay under their lists' licences (EasyList and EasyPrivacy: GPL-3 or CC BY-SA 3.0; uBlock's lists: GPL-3), named in each `rules.txt`.

Rejected: recording whole pages (HTML, scripts, responses) into this repository for replay (the copyright of every site recorded, the user's data on signed-in pages, the size); capture through DevTools' HAR export (several steps per page through a week of daily use, and no Shield verdicts in it).

**Revisit if** the acceptance run of 30 recorded pages (M2) needs pages replayed in the engine: then a replay archive kept outside the public repository, or pages written for the purpose.

### D24. Licence: AGPL-3.0-or-later
The owner's decision (O1, M2). Renegade is licensed under the GNU Affero General Public License, version 3 or any later version. The full text is in `LICENSE`, and every crate's manifest says `AGPL-3.0-or-later`.

It keeps every copy free. Whoever shares a changed Renegade must share its source, and so must whoever runs a changed Renegade for other people over a network (a hosted or remote browser), which plain GPL would allow without sharing. It takes the GPL-3 material Renegade uses: uBlock Origin's scriptlets and the filter-list lines in `tests/fixtures/` (EasyList, EasyPrivacy and uBlock's lists). Every dependency allows it: MIT, Apache-2.0, MPL-2.0 (`adblock`), BSD, ISC, Zlib and Unicode-3.0; CEF and Chromium are BSD. Data the app fetches while it runs (filter lists, SponsorBlock) keeps its own licence; O7 is still open.

Rejected: GPL-3.0-or-later (the earlier recommendation; a changed copy run as a service need not share its source), MPL-2.0 (a fork can keep its changes closed outside the files it edits).

**Revisit if** a dependency's licence cannot be combined with AGPL-3.0 (GPL-2.0-only, or anything proprietary). Check each new dependency's licence before adding it (AGENTS rule 5).

### D25. Layer 2's page agent runs in the page's world through the renderer hook; what must apply before the first paint travels with the tab
M2. Shield's cosmetic filtering needs a script in every frame before the page's own, and a way to ask the app for the frame's rules and to tell it what was hidden. The agent is one script of Shield's, given to the engine at start and run by the renderer hook (S4) in every `http` and `https` frame of a tab, in the main world, with a native function that sends process messages to the app. A round trip takes up to half a second while a busy page loads, after its first paint (S4, "Found in M2"), so the generic rules that need no class or id (the same on every site) go in the tab's `extra_info` and apply at once; the site's own answer replaces them when it comes. The rest (the site's own rules, the generic rules for the page's classes and ids) arrives within that round trip.

Rejected: DevTools `Page.addScriptToEvaluateOnNewDocument` with each site's rules, registered as a navigation starts (a session per tab and per cross-site frame, and a redirect lands with the wrong site's rules); a `<style>` added to the HTML by a body filter (blocked by a page's content security policy, visible to its scripts, a handler on every document); a synchronous request from the page to the app (blocked by the page's policy, and visible in its resource timing); the whole cosmetic engine in every renderer process (megabytes in each, and kept current on every list update).

**Revisit if** site-specific ads show before they are hidden often enough to matter (then the site's rules too, sent to a frame's renderer as its navigation commits, or the cosmetic engine in the renderer), or the engine offers isolated worlds through the hook.

### D26. Tracking protection: Chromium's own where it holds, Shield's per request where CEF bypasses it
M2. Third-party cookies, DNT and `<a ping>` are Chromium preferences on the tabs' context, and the ad-tech APIs are Chromium features off: the engine's own mechanisms, with no cost per request. But a request Shield changes (a cleaner address, a trimmed referrer, `Sec-GPC`) passes through a CEF handler, and CEF then gives it its cookies itself, ignoring the third-party setting (S2, "Found in M2"). So such a request carries Shield's own decision: no cookies to or from another site than the page's. That is also the way back: where Shield is paused, a request to another site gets a handler whose only job is to let its cookies go, because CEF cannot make a third-party cookie exception for a site. WebRTC keeps Chromium's default policy, which hides host addresses behind mDNS names: restricting it to the default route left peers without a STUN server unable to connect (rule 8), and the policy between showed the addresses.

Rejected: a cookie filter on every third-party request (a handler costs about 0.2 ms a request, S2; Chromium's setting does the same for free where no handler is needed); `--disable-features` for third-party cookies (none exists that blocks them; the preference does); the `privacy_sandbox.m1.*` preferences (ignored by the engine).

**Revisit if** CEF stops loading cookies itself for intercepted requests, or exposes custom-scope content settings (then a real third-party cookie exception per site, scripts included); or if a STUN-free WebRTC case can be kept working with a route-restricting policy.

### D27. Cookie Monster runs DuckDuckGo's autoconsent in the page's world, loaded by the engine where a banner can be
M2. D4 chose autoconsent's rules; this is how they run. The `consent` pack carries autoconsent's own runtime (its CommonJS build) and compact rules, unchanged, MPL-2.0, at a release at least two weeks old. The page agent loads them through the engine (`load`, D25's channel) in every top frame and in the frames autoconsent's frame rules name, and gives autoconsent its configuration through autoconsent's own `init` message: refuse, never accept; heuristics only in the mode that clicks "reject". Running in the main world, autoconsent calls its eval snippets directly instead of asking a background page to evaluate code. The agent adds a last resort of its own that hides a banner nothing handled, with the pack's words.

Rejected: rewriting autoconsent's rule engine in the agent (some 1,500 rules in a format with a dozen step types, and code-based platforms: solved, D4); running it from the tab's data in every frame at document start (700 KB to parse in every frame, ad frames included); the playwright build (it publishes globals for the page to see); passing the configuration to its constructor (it then starts before it can hide anything); its heuristic modes that click "OK" or "Accept" (the spec's first rule).

**Revisit if** autoconsent's size per frame shows in profiles (then the rules filtered per address by the app, `filterCompactRules`, before they reach the page), or pre-answering is built (a platform's "rejected" cookie, written before its scripts run).

### D28. Scriptlets are matched in the renderer process, from rules that travel with the tab

M2. A scriptlet must run before the page's first script, and the page agent's round trip to the app arrives after the first paint (D25). So each tab carries the scriptlet rules of the lists and the recipes, and the app gives the engine a page script (`renegade_engine_cef::run_subprocess(…, page_script)`): in the renderer process, when a frame's context is created, it matches the frame's address with an `adblock` engine of those rules alone and the `shield-core` pack's scriptlets, and the engine evaluates the code it returns before the page agent, which gets the names for the ledger. Where Shield is paused is the page state: every new tab carries it, and every frame of every tab gets it as a numbered message when it changes (before the reload a pause causes) and as each document starts; a renderer keeps the newest. The scriptlets are uBlock Origin's (GPL-3.0, D24), read from its source as text by the `scriptlets` tool; `adblock` reads only uBlock Origin's old template format, and converting the new one by running uBlock Origin's module would run downloaded code. uBlock Origin's own lists may run its trusted scriptlets, as in uBlock Origin.

Rejected: asking the app when a context is created (there is no synchronous channel, D25); a `<script>` put into the HTML by the body filter (a page's content security policy blocks inline scripts, and response headers cannot be edited, S2); the whole lists engine in every renderer (tens of MB); the code worked out in the browser at navigation (which renderer process will hold the document is not known before it commits).

**Revisit if** the rules each tab carries show in memory (send them once per process), the packs channel delivers `scriptlets.json` at run time (it then travels with the rules), or the engine offers an isolated world (then uBlock Origin's isolated-world scriptlets go there).

### D29. Layer 3's body filter holds whole responses; attribution refuses only a lone script of another site

M2. Station 5 holds a response a rule names until it is complete (S2: the filter gets decoded bytes, and may hold them), up to 16 MB, and gives it to the app on the IO thread; only rule-named responses are held, since every handler costs (S2). HTML filtering rules, which `adblock` refuses, are read by Shield, but which sites one applies to stays `adblock`'s matching: each becomes a hide rule for an element name only Renegade uses (`renegade-html-3`), so hosts, `example.*` and exceptions behave as in every other rule. Only `script:has-text(…)` is taken: what the lists use nearly always, and a parser of HTML for the rest is not worth it yet.

Attribution: the page agent watches insertions only for a rule whose hidden elements keep coming back, and names the scripts in the call stack. Shield refuses one only when it is plain: one script, of another site, at an address the filter syntax says exactly, as the site's `auto` recipe. That is before the verifier exists to try it (recipes.md wants a trial): the safe default here is narrow refusal of other sites' scripts that put back what a list hid, which are ad code, rather than none.

Pruning is lossless: the pruner reads the document's structure and cuts the pruned members and elements out of the text, rather than writing the document again (which reorders keys, and pages can depend on their order). Rejected: `serde_json`'s `preserve_order` and `arbitrary_precision` features (they change JSON output across the workspace, and the document would still be written anew); holding every response (cost, and the page waits for each); a streaming JSON pruner (API answers are small; possible later, S2); HTML filtering by a full HTML parser (a new dependency for some 20 rules); refusing the innermost script whatever it is (a framework's `append` would be refused and the site broken); refusing a site's own script automatically.

**Revisit if** the verifier is built (then automatic recipes are trialled, and may go wider), large API answers show the hold in timings, or the lists' other HTML rule forms matter.

### D30. The verifier probes in the page agent and judges automatic recipes on the next page

M2. The verifier's probes run in the page agent, which is already in every frame, reads computed styles and can undo its own hiding: two and eight seconds after load, in the top frame, where Shield is on. What it can fix in the page it fixes at once (show content Shield hid, hide an anti-adblock wall, let a locked page scroll), because a reload costs the user their place; the app keeps each fix as the site's `verifier` recipe so the next visit starts fixed. Missing symbols are answered with stand-ins found by the stand-ins' own names (`google-analytics.com/…`), and run in the page through the engine's `load`, so a page that needed a refused analytics function works without a reload. An automatic recipe is trialled on the site's next page against the text of the page it was made on, not by reloading the page the user is reading; a failed trial takes the recipe back and reloads, twice at most a page.

Rejected: the verifier in the app reading the page over DevTools (no such channel in a shipped build); a reload for every trial (the user's page jumps under them); a table of symbols to stand-ins in Rust (site knowledge: the stand-ins' names already say what they replace).

**Revisit if** probes after large DOM changes are needed (single-page apps), or the trial's text threshold misjudges real sites (the owner's fixtures).

### D31. A video site's player guard is aimed by a pack-only recipe field; documents' inline JSON is pruned like an answer

M2. The player guard (shield.md, YouTube) is a mechanism of the page agent; what it watches is the site pack's: a `guard` field in the recipe vocabulary naming the player, its ad state, the video, the skip buttons and the ad-blocker dialog, as plain CSS selectors. It widens the vocabulary (recipes.md asks for a decision), so it is for `pack` recipes only, like `script`: an AI-written or imported recipe cannot mute, seek or play anything. The guard mutes, seeks to the end of the ad video, presses skip and plays a paused video; it neither sends nor reads anything beyond the page. The pack's `prune` covers the JSON a watch page assigns inline (`ytInitialPlayerResponse`), through the same lossless pruner: the variable is the path's first key; and a `**` step reaches feed items wherever YouTube nests them, as its answers change shape often.

Rejected: the guard as a pack `script` (it would be code in a pack where data does, and a pack script runs nowhere yet); the guard's selectors in Rust (site knowledge, rule 4); HTML filtering for the inline player response (it would take the whole script, which the page needs).

**Revisit if** ads come stitched into the stream with no marker the guard can see, or a second video site needs more of the guard than YouTube does.

### D39. The packs channel: Ed25519 and SHA-256 through `ring`, whole files, versions that count up, no source while the repository is private

M2 slice 4. Packs are signed with Ed25519 and their files named by SHA-256. Both are checked with `ring`, already in the tree through rustls, so no new dependency. The pack key is its own (SECURITY.md). Its private half is the packs repository's Actions secret, and a workflow started by hand, on Linux, signs what changed: a fix needs neither a release nor someone's machine.

- **Versions:** a pack's version is a number, one up at each signed change. Each seed copy carries the version whose files it is, and only a newer version is taken, so an older signed one cannot be played back.
- **Activation:** Shield's data and the site fixes are loaded at once. The others load at the next start, because their subsystems take them only then.
- **No source yet** (until D168 set it): while the packs repository is private, a download would need a token, and none may ship (as O11 says of releases). So Renegade runs on its seed copies, and `--packs-source` points a run at a local copy for checks.

Rejected:

- BLAKE3, which the app update's manifest names: a new dependency, for files of a few hundred kilobytes.
- A token in the app.
- Per-pack check intervals: one interval, six hours, until a pack needs another.
- Loading every pack at once: the filter lists' index, the consent library and the search engines are taken at start by the lists' compiler, the engine and the shell, and each would need its own reload.

**Revisit if** the packs repository goes public (set `SOURCE`, and name the host in ARCHITECTURE §12; done in D168), a pack that loads at the next start needs to load at once, or the app update (M8) settles on another hash.

### D32. Renegade is non-commercial, so SponsorBlock's data can be used

M2. The owner: Renegade is not commercial. It sells nothing and has no paid tier or paid placement; the house ad (D14) is a static link to the project's own site, off unless the user allows it. So SponsorBlock's database (CC BY-NC-SA) can be used. Slice 12 looks segments up by hash prefix, credits SponsorBlock in the UI and the README, and shares whatever it derives from the data under the same licence. Resolves O7.

**Revisit if** Renegade ever earns money: paid features, paid placement, or a paid house ad.

### D33. Cloaked trackers: the lists' names now, Chromium's alias chain with M12's own build

M2. Uncloaking stays with the cloaked names the filter lists carry (EasyPrivacy: some 35,600), and Renegade sends nothing new for it. With M12's own CEF build, a patch passes Chromium's alias chain to Shield, which runs the lists on every name in it. No IP list. Resolves O19 with options (a) and (c).

Rejected for now: a resolver of our own (a new outbound connection and a second lookup per new name); address checks for uBlock Origin's `$ipaddress=` rules (4 rules apply, and two of them hold every third-party script until its name resolves).

**Revisit if** daily use finds cloaked trackers the lists miss: then the resolver of our own, option (b).

### D34. Bounce tracking: a known gap in M2, Renegade's own in M3

M2. Bounce tracking stays a gap in M2. Third-party cookies are blocked and storage is partitioned, so a site a tab passes through gets only its own first-party cookie, and the redirect trackers that carry their destination are skipped already. M3 builds Renegade's own with the personas' storage work: a site passed through without the user's interaction that stored something gets its cookies and storage cleared after a grace period, unless the user interacts with it later, and the clearing goes in the ledger of the page the tab landed on. Resolves O20 with options (c), then (a).

Rejected: finding out why Chromium's own mitigation (DIPS) records nothing in Renegade (it may need a CEF patch, and M3's own covers the same ground).

**Revisit if** M12's own build makes Chromium's mitigation work.

### D35. DuckDuckGo is the default search engine, and first run asks

M2. The owner chose DuckDuckGo as the default: the `search` pack's `default`, no longer a placeholder. The first-run page keeps asking, Settings can change it, no engine pays to be the default, and the address bar fetches no suggestions (until M4, which keeps them off by default). Resolves O9.

### D36. Codecs through Windows' own decoders; Widevine through the component updater, for that component only

M12, the owner's decision of 2026-11-28 ("Build it, with codecs"). M12's own CEF build turns on H.264, HEVC and AAC through Windows' own decoders (Media Foundation), so Renegade ships no patented decoder of its own. Whether that is enough for the patent licences: closed by D149, the owner's call to build with the codecs (and FFmpeg's software decoders are in that build too). Widevine comes through Chromium's component updater, for that one component only: a row in ARCHITECTURE §12 and an off switch, fetched only once the user allows it, the first time a page asks for DRM. Paid streaming that needs a VMP-signed build stays a gap until then. Resolves O3; the licence check is D149.

### D37. Certificate revocation data travels with packs

M12. Chromium's revocation data (CRLSets) is shipped as a pack through the packs channel, not fetched by Chromium's component updater, so no new connection is added. Resolves O18. How CEF takes one was a ⚠ until spike S10: from the user data folder, once the CRLSet component registers (D150).

### D38. A recipe field keeps a site's documents at their address as asked

M2, on the owner's "add it" (PR 32's question). The recipe vocabulary gains `asked`: URL patterns of the site's documents (pages and frames) that Shield loads at their address as asked, with no tracking parameters taken off and no redirect tracker skipped. Every origin may use it, as each pattern must lie within the recipe's site, like `match`, and it only loosens Shield's address cleaning for the site's own documents, which a `@@…$removeparam` rule can already do for the lists' parameters. The verifier writes it: when a page comes back with an error once Shield took parameters off its address, the page's place (its address up to the query, with any query) joins the site's `verifier` recipe, so the next visit loads as asked at once; the recipe is shown, switched off and deleted in Settings like any.

Rejected: keeping the exact address (the next link to the same page carries other parameters, and it would break again); a `@@…$removeparam` rule (it reaches neither the pack's parameters nor its redirect trackers); waiting for the page loaded as asked to pass before keeping the place (state carried across the navigation, for a case that leaves parameters on one place of a site at worst).

**Revisit if** sites are found where one place needs its parameters and the rest of the site is better without, at a finer grain than a path.

### D40. SponsorBlock: the app looks segments up by hash prefix; the page agent asks until they are in

M2 slice 12, on D32. The page agent finds the video's id in its frame's address and asks the app. The app takes only an 11-character id, hashes it (SHA-256, with `ring`, already in the tree), fetches the answer for the first four hex characters through `Engine::fetch` (D22: no cookies, no referrer), keeps it in memory for an hour, and picks the video's segments out of it. The prefix length is a constant in Rust, not pack data: it is the privacy guarantee. The endpoint, the sites, the player's selectors and the categories are the `shield-core` pack's `sponsorblock.json`, not a recipe field: the recipe vocabulary is for fixing a site, this is a service Shield uses on the sites the pack names, and the vocabulary is another session's. Until the answer is in, the app answers "wait" and the agent asks again every half second: the engine cannot send a frame a late message, and a lookup takes a few hundred milliseconds. The agent skips (it sees the video's time); the ladder is skip, mark only, off (Settings › Shield), and in the page Undo or seeking into a segment plays it; each skip is a ledger line (rule 7). Renegade keeps nothing derived from SponsorBlock's data beyond that hour in memory, and credits it with its licence in the note over the player, in Settings and in the README.

Rejected: hashing in the page (WebCrypto is there, but the app must vouch that only a prefix leaves, and the page's world is not trusted); answers kept on disk (the prefixes looked up are a coarse history of what was watched); a longer prefix (fewer videos share it); an engine message to a frame for the late answer (an engine change for half a second of waiting at most).

**Revisit if** the wait shows (a sponsor read in the first second plays), or per-category choices are wanted.

### D41. Identity values are derived per top-level site in the renderer; workers get theirs through the DevTools pause, shared workers through the body filter

M3. The values a persona shows a site (D13) are keyed by the **top-level** site, the registrable domain of the tab's page: a frame of another site shows the same device as the page around it, and a third-party frame present on many sites sees a different device on each, so it cannot link the persona across them. In frames, the renderer works the values out itself: the tab's `extra_info` carries the persona's identity key, `HMAC(seed, "identity")` (never the seed), with the persona's constant answers and the sites in truth mode; the app's page script, in the renderer process, finds the frame's top-level site, derives `HMAC(key, site)` and returns the identity script with its values filled in, which the hook runs first. The top-level site is the main frame's URL where the renderer has it, and otherwise the last of `location.ancestorOrigins`, read by the hook before the page's scripts: in a cross-site iframe's own process the renderer has no main frame (S4, "Found in M3"). Dedicated workers (`blob:` and module ones included) and the service worker get the same values from the browser process, which knows the tab's page: each is held at start by DevTools auto-attach, given the identity script with `Runtime.evaluate`, then let run (about 0 to 20 ms a worker on an idle page). Shared workers, which are no DevTools target, get it prepended to their scripts by the body filter (station 5), with the values of the page whose request it is. The engine overrides of layer 1 go to every attached target the same way (S4). Resolves O15.

What stays real until M12: a shared worker made from a `blob:` URL (no route reaches it), `navigator.platform` in every worker and `navigator.userAgent` in the service worker (so neither is changed anywhere: the OS family is never faked, and the user agent is never set per page).

Rejected: the browser process sending each document its values as the navigation commits (which renderer process will hold a frame is not known before it commits, D28); DevTools `Page.addScriptToEvaluateOnNewDocument` per frame target with its values (a session and a round trip per cross-site frame before it may run, and a redirect lands with the values of the wrong site); values keyed by each frame's own site (a tracker's frame would see one device on every site); wrapping `Worker` and `SharedWorker` in the page to start workers from a `blob:` that loads the original (breaks relative URLs, module workers and pages whose content security policy refuses `blob:` workers: rule 8); accepting the worker gaps until M12 (a worker's OffscreenCanvas and `navigator.gpu` would give away the real GPU the window hides, at the cost of a few milliseconds a worker).

**Revisit if** the pause shows on busy pages (then only workers, not frames, are paused, with layer 1's overrides set in the frame's process by other means), Chromium starts masking `location.ancestorOrigins` (then the top site travels in the page state), or M12's own build moves identity into the engine.

---

### D42. Background tabs are frozen by Chromium's own policy: all but the two seen last, with a per-site way back

M4, on the owner's choice ("A: Chromium's, count"). Tab ageing's "sleep" is Chromium's `InfiniteTabsFreezing`, switched on from the command line with `num_protected_tabs/3` (the shell's page is one of the three: S6, "Background tabs frozen"): a tab out of sight is frozen, except the shown tab and the one seen before it, and frozen tabs wake for 5 s every minute (Chromium's defaults). Chromium's own opt-outs keep a tab running that plays sound, is in a call, captures, holds WebRTC, Web Locks or IndexedDB locks, or is loading. The way back (rule 7) is per site: Settings › Background tabs lists sites whose tabs are never frozen, stored as one setting (`tabs.keep_running`) and given to every persona's jar as Chromium's discard exceptions (`performance_tuning.tab_discarding.exceptions_with_time`), which freezing follows. Showing a tab unfreezes it at once.

What it is not: the spec's discarding after 30 minutes, which frees memory and reloads on focus. Freezing keeps the page and its state, and needs no restore.

Rejected: a timer of our own over DevTools freezing (B: per-tab clocks, the opt-outs rebuilt, and DevTools freezing ignores the policy's own exceptions); Chromium's time-based parameters (`freezing_visible_protection_time` and the like belong to `CPUMeasurementInFreezingPolicy`, a CPU-measuring variant); one global off switch (the per-site list is the ladder; add one if a whole class of pages breaks).

**Revisit if** a page that must run in the background breaks often enough that users need a list before they know the site, Chromium removes or renames `InfiniteTabsFreezing`, or M4's stale and shelve need the time a tab was last seen (Renegade keeps none yet).

---

### D45. Identity layer 1: languages per persona context, CPU cores per site, tabs made blank

M3. Layer 1 sets two things. Each persona's request context is made with the user's first language only (CEF's `accept_language_list`), so every frame and worker reports it, shared workers too. The CPU core count is overridden per top-level site (`Emulation.setHardwareConcurrencyOverride`): the page gets it before each top-level navigation starts, from `on_before_browse`, and every cross-site frame and worker gets it as DevTools holds it at start (D41). The engine works it out itself, from the key the tab carries and a function the app gives it at start, so no navigation waits for the app. A tab's browser is made with no address; its session is set up and its first page's overrides sent before that page loads, because made with its address the first page could run before the override arrived, and a worker could be held at start without the engine hearing of it.

Not overridden: the user agent and its client hints (per target they would contradict shared workers, which no override reaches; set once for the whole engine if ever), the screen (a smaller screen than the window is a contradiction), the time zone (strict mode), geolocation (the prompts).

Rejected: setting the language preference after the context is made (pages never see it); asking the app for the overrides as each navigation starts (a navigation can start inside one of the engine's own methods, while the app holds its lock); sending them from a task posted at the navigation's start (the first page and fast pages ran before them).

**Revisit if** shared workers can be given overrides, or the client-hint brands become a problem (then the brand list, set once for the whole engine).

### D46. Identity layer 2: one script, patched again once a secure context is complete; workers at their first script

M3. Identity layer 2 is one script (`renegade-personas`' `identity.js`) with the values of the persona and the tab's top-level site (D41), run in every frame of a web page by the renderer hook (also `about:blank`, `srcdoc`, `blob:` and `data:` frames, whose own prototypes would otherwise answer for the real machine), in dedicated and service workers at a DevTools breakpoint before their first script, and in front of a shared worker's script. Canvas, WebGL and audio read-backs are perturbed by a few low bits chosen by place (WebGL's only from the default drawing buffer: a framebuffer object's pixels are data the page computes with, as GPU picking's object ids, and a flipped bit there picks the wrong object), so the same content reads the same on a site and differently on another; WebGL's and WebGPU's graphics card names come from the identity pack; fonts can't be listed; battery and network are constants; device labels are fiction. Live (three local sites, debug build): the page, a blank frame, a cross-site frame and its worker, a dedicated, a `blob:` and a shared worker agreed on every answer within a site and differed between sites.

The secure-context features (WebGPU, battery, local fonts, media devices) are added to a frame's context after the renderer hook runs, and a microtask queued there runs before that, because CEF's eval runs microtasks at once. So the script patches them again from a mutation observer's first callback (the parser runs microtasks before each of the page's scripts) and from a microtask (a frame made while a script runs, where the hook's microtask waits). Their answers all come through promises. A worker held at start lacks them too, so it gets the script at an instrumentation breakpoint before its first script, where it has everything, and the debugger is then switched off: about 3 to 4 ms more per worker (debug build).

The top-level site in a cross-site frame's own process is the last of `location.ancestorOrigins`, read before the page's scripts; the page script gets it as the page, which also makes a site's Shield pause reach its cross-site frames' scriptlets (the M2 gap). A pause on one page, not the whole site, still does not: the frame knows only the top page's origin.

Rejected: evaluating the script in a worker held at start (the secure-context features are not there yet; a diagnostic evaluated there that read more of the context hung the worker and its page); a timer for the late patches (the page's scripts run first); defining the late properties ourselves before Chromium does (Chromium redefines them, or would fail to); `Page.addScriptToEvaluateOnNewDocument` (D41's reasons); random noise per read (a site reading twice would see it change: detectable, and no less linkable than stable noise per site).

**Revisit if** Chromium installs secure-context features before the hook, a page is seen reading one of them synchronously before its parser's first checkpoint, or the worker breakpoint shows on busy pages.

### D50. Chromium keeps no history of its own

M4. Settles O17 ([S8, Found in M4](spikes/S8-site-data.md#found-in-m4-chromiums-own-history)). The tabs' request context sets `history.saving_disabled`, like its other preferences (`privacy.rs`), and Chromium's `History` database in the profile then records no visit: Renegade's own history (`renegade-nav`) is the only one, so Scrub and "Forget site" have no second copy to clear. S8's attempt failed only because it passed an empty error string, which the binding turns into a null pointer that CEF refuses (found in M1).

Rejected: deleting the file at shutdown (a crash would keep it); clearing it with Scrub (a copy no one reads, kept for nothing).

**Revisit if** the preference stops working in a later Chromium: the check is in S8.

### D51. The shelf restores a tab's page, persona and trail, not its back and forward

M4. The spec asks the shelf to keep a closed tab's "full state": address, back/forward history, scroll position, persona, trail. CEF can read a tab's navigation entries (`BrowserHost::navigation_entries`, `get_navigation_entries` in CEF 156's binding) but has nothing that gives a new browser a list of entries: no setter is in the binding. So a restored tab starts with its own page and an empty back/forward list. The shelf keeps the address, title, persona and the name of the trail it was in, and puts the tab back under the tab it was opened from while that one is open in the same run (at the end otherwise). Its items expire with the history's keeping period (Settings › History, 90 days by default), and while the history is off, or for a burner's tab, closing shelves nothing.

Rejected: replaying the back/forward entries as navigations (each would load and count as a visit, and pages with forms or POSTs would misbehave); a separate expiry setting for the shelf (one period for what Renegade keeps of your browsing is simpler; a second when someone asks).

**Revisit if** CEF gains a way to restore navigation entries, or Chrome-style session restore becomes reachable through it. Scroll position is part two: done, D147.

### D52. Peek opens with Shift+click and is kept with Ctrl+Enter, not Enter

M4. The spec says Enter promotes a peek to a tab. But the peek is a page with the keyboard, and Enter is the page's: a search box or a form in it would be sent, not kept. So Ctrl+Enter keeps it (and the peek's pane in the sidebar, "Open as tab"), and Esc closes it, as the spec says. Shift+click is Chromium's "open in a new window" (`WindowOpenDisposition::NEW_WINDOW`, confirmed live in M4, S6 "Peek"); the engine reports it as `EngineEvent::PeekRequested` instead of a tab. A peek is a tab view the app keeps aside, over the page area with a margin, in its opener's persona; it is in no tab list, history or session until kept, and goes when another tab is chosen.

Rejected: Enter (above); a keyboard hook that tells whether the page's focus is in a field (a round trip into the page, and wrong for pages that handle Enter themselves).

**Revisit if** people expect Enter all the same: the peek could take Enter only while nothing in it has focus.

### D60. The vault's secret lives in Windows Credential Manager, called from `renegade-app`

M5. The secret that opens the vault (D61) is a generic credential of the signed-in user in Windows Credential Manager, named `Renegade vault <the vault's id>`, kept on this computer only (`CRED_PERSIST_LOCAL_MACHINE`: it never roams with a domain profile). Windows encrypts it with DPAPI under the user's login, so the vault opens with that login and no prompt. The three calls (`CredReadW`, `CredWriteW`, `CredFree`) are in `renegade-app` (`keystore.rs`), through `windows-sys`, already a dependency; `renegade-vault` takes a `Keystore` trait and stays free of FFI (rule 3), tested with an in-memory keystore.

Rejected: the `keyring` crate (a second `windows-sys` version and more for three calls, and its own idea of names); DPAPI's `CryptProtectData` with the wrapped secret in `vault.db` (then a copy of the profile carries the vault and its key together, opened by anyone who gets the user's DPAPI master key; a Credential Manager entry stays behind when the profile folder is copied, which is the acceptance item "without the OS keystore entry the vault cannot be opened").

**Revisit if** Renegade runs on macOS or Linux (Keychain and the Secret Service behind the same trait), or a profile should move between computers with its vault (then an export, not a roaming entry).

### D61. Vault crypto: ring's ChaCha20-Poly1305 with random nonces, HKDF, and Argon2id for the master password

M5. Three keys. The **keystore secret** `S` (32 random bytes) is the Credential Manager entry (D60). The **wrap key** is `HKDF-SHA256(salt: the vault id, S ‖ Argon2id(master password, salt))`, or of `S` alone without a master password; it encrypts the **vault key** `K` (32 random bytes), and `meta` keeps the result. Records are encrypted under `HKDF(K, "record")` with ChaCha20-Poly1305, a fresh random 96-bit nonce each time and the record's id and kind as associated data, so a record moved to another row does not open; `site_hash` is `HMAC-SHA256(HKDF(K, "site"), site)`. Without the keystore entry the vault cannot be opened, with or without the master password; with one, both are needed, at start and after the auto-lock (15 minutes without use by default). Changing the master password wraps `K` again and leaves the records alone. Argon2id costs 64 MiB and three passes with one lane (RFC 9106's second recommendation); `meta` keeps the cost, and one outside 19 MiB to 1 GiB or two to ten passes is refused, so a damaged or hostile file can neither hang the start nor weaken the KDF. Keys and decrypted records are zeroed when dropped (`zeroize`); ring's own key schedules are not, which is accepted (an attacker who reads the process's memory is out of scope, SECURITY.md).

The spec said XChaCha20-Poly1305. `ring`, already in the tree, has only the 96-bit-nonce ChaCha20-Poly1305; with random nonces under one key that is safe for some 2^32 encryptions, and a vault makes thousands in its life. That saves a second AEAD library. `argon2` (RustCrypto, MIT or Apache-2.0, without its default features) is the one new crate, for the KDF `ring` does not have.

Rejected: XChaCha20-Poly1305 from `chacha20poly1305` (a second AEAD implementation for a nonce space the vault does not need); PBKDF2 from `ring` (weak against GPU guessing, where the master password is the whole defence of a copied file plus keystore entry); the master password as a UI gate only, with `K` opened by `S` alone (then it protects nothing on disk).

**Revisit if** the vault ever encrypts under one key at a scale near 2^32 (sync, say), or the external review before the public release asks for something else.

---

### D65. Withdrawn

Withdrawn.

---

### D66. Withdrawn

Withdrawn.

---

### D67. Withdrawn

Withdrawn.

---

### D68. Withdrawn

Withdrawn.

---

### D69. Withdrawn

Withdrawn.

---

### D70. The app's release manifest: SHA-256 like the packs, unknown fields ignored, relative URLs, the installer past three quarters

M8 slice 1. The release manifest names files by SHA-256, checked with `ring`, as the packs do (D39): no BLAKE3 dependency, and one hash function for the whole updater. The signature check is the packs' (`signed` in `renegade-updater`), against the update keys.

- **Forward compatible:** unknown fields are ignored (the packs' manifest refuses them), so a release can add a field without cutting older clients off. A change they cannot read raises `schema`, and they take the installer. A patch in an `algo` the updater does not know is left out.
- **Relative URLs only:** every file, patch and installer URL is a relative path of plain names, fetched from the source the user set. A manifest cannot send the updater to another host, and a fork's source serves its own files.
- **Paths:** relative, `/` between plain names (upper case allowed, as the engine's `locales/en-US.pak`), no Windows device names, unique ignoring case.
- **Planning:** every file installed is hashed; a release file whose hash is installed anywhere in the version is linked from there, else the smallest known patch from a file installed, else the full file. The installer is taken when the planned download reaches three quarters of it, or the launcher is older than `min_launcher`. The fraction is a guess until M8's patch measurements.

Rejected: BLAKE3 (a new dependency; SHA-256 over the engine's few hundred megabytes takes about a second); refusing unknown fields (one new field would strand every older install).

**Revisit if** the measured patch sizes call for another fraction, or hashing the installed version at each check is too slow (then keep its manifest beside it and trust its hashes).

### D71. `zstd-ref` through the `zstd` crate, the old file in memory

M8 slice 2. Patches and full files use the `zstd` crate (=0.14.4, BSD-3-Clause, the zstd C library built in), the spec's format, and the one new dependency the app update needs. Patches are made at level 19 with long-distance matching and a window covering old and new together, as `zstd --patch-from` does; applying holds the old file in memory as the reference prefix (a few hundred MB for the engine's DLL, for the length of one file's patch). Decompression is counted and hashed as it streams, so a patch cannot grow past the size signed.

Rejected: `ruzstd`, the pure-Rust decoder (no encoder with a reference prefix, so the release tool would need the C library anyway); a bsdiff-family format first (the spec says measure first).

**Revisit if** the measured patch sizes for executables are poor (then `bidiff` as a second `algo`), or holding the old file in memory is too much on small machines.

### D72. The install layout: markers beside the versions, the launcher counts failures and judges health

M8 slice 3. `renegade-updater::install` keeps the spec's layout; health, failures and roll-backs are files beside the version directories (`<version>.healthy`, `.crashes`, `.bad`), not a database, since the launcher has no store and must work when the app cannot start. The launcher is its own crate (`renegade-launcher`, no CEF), built as `renegade-launcher.exe` so its name does not collide with the app's `renegade.exe` in `target/`; the installer places it as `renegade.exe`.

- **Health:** the launcher waits for the version it started; still running after a minute, it is healthy. The spec's "and shown a window" is not checked: the app would need to tell the launcher, for a version that hangs before its window, which has not been seen.
- **Failures:** an exit with a failure code before health counts, across launches; the third rolls back. An exit with success (the user closed it) does not. A second start while Renegade runs used to fail (CEF's `initialize` returns false once Chromium's process singleton hands the arguments over), so three quick starts of a new version would have rolled it back. Checked: CEF's `get_exit_code()` then says `CEF_RESULT_CODE_NORMAL_EXIT_PROCESS_NOTIFIED`, which the engine reports as `Error::HandedOver`, and the app exits with success without saving its empty state.
- **Downloads in memory:** the fetch function returns bytes; patches are small and the largest full file (the engine's DLL, compressed) is tens of megabytes. Resume comes with the app's download side.
- **Launcher version:** `LAUNCHER` (1), passed to the app as `RENEGADE_LAUNCHER`, for the plan's `min_launcher`.

Rejected: the app marking itself healthy (a change to the app for a signal the launcher already has); the launcher replacing CEF's bootstrap (D21 stays: the launcher starts the bootstrap).

**Revisit if** a version is seen hanging before its window.

### D47. Truth mode: a table of its own, a tag in the page state, the card as the identity ledger

M3. Truth mode is kept per persona and site in `persona_truth` (persona, site, scope), not as a column of `persona_site`, whose rows are accounts and need one. Its effect reaches both places identity is worked out: the browser process (layer 1's overrides and the workers' script, through a list the overrides function reads) and every renderer (the frames' script), through the page state Shield's pauses already travel in, so a change reaches open pages at once and the page reloads past the cache, as a Shield pause does. A site is named there by its truth tag, `HMAC(site key, "truth")` cut to 128 bits, which tells a renderer neither the persona nor the site. `hardware` and `everything` take layers 1 and 2 off the site; `location` waits for the geolocation prompt. The identity pack's `truth.json` lists sites where truth mode is offered (a line on the card, the chip's border), never switched on.

The identity card in the persona pane says what the showing page's site is told (character, home, browser, cores, graphics card) and holds truth mode's controls: it is identity's ledger and its way back (rule 7). No count of answers: the identity script has no channel to the app and must leave nothing the page can reach.

Rejected: new views for the tabs whose truth mode changed (the tab carries its identity at creation: every open tab of the persona on the site would need moving); the site's name in the page state (any renderer could read which sites a persona trusts); a count from the page agent (it does not see the identity script's answers).

**Revisit if** the identity script gets a channel of its own (then the count), or the languages become per site.

### D48. The location question: Renegade's prompt, the place by default, the real location as truth mode

M3. A page's question for the location goes to Renegade, not Chrome's prompt (`PermissionHandler::on_show_permission_prompt` for geolocation alone; the engine keeps the callback and the app answers with `Engine::answer_permission`), shown in a shell pane while its tab shows: the persona's place (default), the real location, or no. The location a page gets is an override every site of the persona has from the start (the home's stand-in, with layer 1's overrides), so the answer is only the permission, which Chromium remembers per site as it always does: allowing gives the place, and a later visit asks nothing and still gets it. The real location is truth mode's `location` scope (D47), so it is kept, shown on the identity card and taken back there; the tab's overrides are worked out again before the permission is granted, so the page never sees the place first.

Rejected: Chrome's prompt with the override always on (no way to choose the real location); a remembered answer of our own beside Chromium's (two places to forget it); the location per site (the place is the character's home, fiction told to everyone alike, D13).

**Revisit if** camera, microphone or device choosers need answers of our own (then the same handler, more kinds), or a site's frames need the location before the page's overrides reach them.

### D73. The release tool is a binary of `renegade-updater`; names are content hashes; it checks what it signs

M8 slice 4. The release tool is `renegade-updater`'s `release` binary, as Shield's tools are binaries of `renegade-shield`, not a crate in `tools/`: it is the manifest types, the patch format and the check, plus argument parsing. It signs with the update key's private half read from a file (`--key`, the PEM `scripts/new-signing-keys.ps1` writes; in the Release workflow, a secret written to a temporary file), and refuses to write a manifest the app's compiled-in key would refuse.

- **Names:** `files/<sha256>.zst` and `patches/<old>-<new>.zst` (32 hex digits of each hash), so releases share one folder and a file unchanged across releases is stored once.
- **Patches:** from the file at the same path in each of up to three earlier versions given; a patch no smaller than the full file is dropped. The newest earlier version should come first, but order does not matter to the client, which takes the smallest patch from a file it has.
- **Measured:** a one-line change in a debug `renegade.exe` (15 MB): a 1,978-byte patch against 3.7 MB compressed.

Rejected: signing with `openssl` in the workflow as the packs do (two tools to keep in step, and no check that the result is one the app takes); a crate of its own (no code to share it with but this crate's).

**Revisit if** the release tool needs code from crates `renegade-updater` should not depend on.

### D62. Logins fill from the address bar's list window, in the tab's top frame only, by a script the app runs on a click

M5. When a login field of a tab's top frame takes the keyboard, the vault's part of the page agent says where it is; the app lists the site's logins in the list window the address bar uses (D16: an owned frameless window over the tab, one at a time), placed under the field. The window never takes the keyboard, so the field keeps it; a click on a row is the user gesture. The app then runs `fill.js` in the tab's top frame (`Engine::run_script`) with the origin the tab showed at the click, and the script fills nothing unless the frame still shows it. The script refuses hidden, off-screen, zero-sized, transparent and disabled fields. "Sign in as" is the same script with the form sent, from a button in the top bar, shown when a page of the site asks for a password and the tab's persona has a login there. The page never sees a username before a pick: the list is outside the page.

Frames: only the top frame is ever filled, so a cross-site frame never is. A same-site frame's login form is not filled either (`run_script` reaches only the top frame, and the agent of a frame does not know where the frame sits in the tab); sign-in pages rarely put their form in a frame.

Rejected: a dropdown drawn by the agent in the page (the page could read every saved username, its own world being the page's; spec rule 9); a message from the app to the frame's agent (an engine change, and the agent shares its world with the page, so it is no safer than `run_script`); a second popup window (the engine has one, and two lists over a tab at once make no sense).

**Revisit if** same-site frame logins turn out common (then an engine message to that frame, with the frame's committed URL checked by the engine), or the list needs the keyboard (arrow keys from the page's field).

### D74. The installer is Inno Setup; the portable zip is the install layout with a marker

M8 slice 5. The Windows installer is an Inno Setup 6 script (`packaging/windows/renegade.iss`), compiled by `scripts/package.ps1`. Inno Setup does per-user installs without administrator rights, shortcuts, an uninstaller and the installed-apps entry, all of which a Rust installer would need COM and the registry for: FFI `unsafe`, which rule 3 keeps out of every crate but the engine and the app. Its licence is permissive and it is not shipped, only used to build. The installer copies the layout (launcher, `versions/<version>/`) and writes `current.json` itself (a few lines of its Pascal), keeping the version it replaces as `previous`; the updater's clean-up removes older ones later.

- **Portable:** the zip is the same layout with a `portable` file beside the launcher, which then passes `--profile=<folder>\profile`. The updater works on it as on an installed copy.
- **The sandbox's permission (S6):** the installer grants `chromeInstallFiles` and `lpacChromeInstallFiles` read and execute on the install folder with `icacls`, inherited by the versions the updater adds. A zip cannot carry it, so the portable launcher grants it on its own folder at each start (about a tenth of a second; a copied folder loses it, so once is not enough). Checked: no "Sandbox cannot access executable" after `navigator.xr.isSessionSupported('immersive-vr')` on the installed build and the portable copy; with the grant removed, the error is back.
- **Checked on this machine:** a silent install to a folder, a start through the launcher, an upgrade to a second version (`previous` kept), the uninstall (folder, installed-apps entry and Start menu shortcut gone), and the portable zip (profile beside it).

Rejected: a Rust installer (FFI `unsafe` for shortcuts and the registry, or shelling out to PowerShell); WiX and MSI (per-user MSI is awkward, and more to learn for the same result); NSIS (its scripting is harder to read than Inno's).

**Revisit if** Inno Setup stops being maintained, or an MSI is needed for managed deployment.

### D75. The AI core is blocking: `ureq` on the queue's own thread; the cache in memory

M6 slice 1. `renegade-ai` speaks HTTP with `ureq` 3, already in the tree through CEF's downloader, blocking, plain HTTP without its TLS features. The spec's job queue runs one job at a time, so it needs one thread, not a runtime: the queue owns a worker thread, features submit jobs and poll or wait on a handle. Nothing in the app uses Tokio yet (ARCHITECTURE §4 says it would); the queue does not bring it in for one thread.

- **Only servers on this computer** (loopback: the local model, Ollama). `ureq` is a second network stack, which D22 rejected for downloads: no proxy settings, no Secure DNS, its own certificate checks. None of that matters for a loopback address, so the provider refuses every other host, and HTTPS (no TLS stack joins the build). A connect timeout of 10 s, 10 minutes for a call (a local model on slow hardware), no redirects, at most 64 MB of answer.
- **The cache** is in memory, a day per answer, emptied when it passes 1,000 answers. The spec's `ai_cache` table waits for a feature whose answers must outlive a restart; Forge keeps what it learns as recipes.
- **The budget** counts in millionths of the user's currency, at the provider's price per million tokens (from the `models` pack or the user), by calendar month in UTC. The queue holds the month's spending; the app saves it in its settings.

Rejected: Tokio with an async HTTP client (`reqwest`, `hyper`): new dependencies and a runtime for work that is one call at a time; the engine's network (`Engine` requests): ties the AI to CEF, so the crate could not be tested without it (rule 3), and gains nothing for a server the user chose.

**Revisit if** a feature needs several AI calls at once (then a small thread pool, or a runtime if the app has one by then), or streaming answers to the screen. **Revisited by design at the API-key slice:** remote providers go through the engine's network (D22): `Engine` gains a request that POSTs a JSON body with headers, with its own off switch and §12 row, and remote providers are routed through it; `ureq` stays for loopback only.
### D49. Bounce tracking: what counts, an hour's grace, the user's click as the exemption

M3, settles what D34 left open. A **bounce** is a site a tab passes through to another: a step of a server's redirect (CEF's `on_before_browse` with `is_redirect`, now `EngineEvent::Browsing`), or a page that sends itself on within 10 seconds of its start with no click or key from the user on it, by no click of theirs and not from the browser's own controls (the app marks the navigations it starts: the address bar, back and forward); it must differ from the site the chain of such steps started at and from the one it goes on to. **Used** is a trusted click or key on one of the site's pages in its top frame, which the page agent reports (`touched`, once a page). The **grace period** is an hour from the last pass; then, unless used since, the site's cookies, storage and service workers in that persona are cleared through a tab of the persona as it starts a navigation (Scrub's commands). **Exempt**: a site used in the last 45 days, one whose account the persona is known to be signed in to, one in truth mode. The page landed on gets the ledger line; using the site is the way back.

Rejected: Chromium's transition type to tell a page's own navigation from the browser's (the binding gives it as a Rust enum, which a combination of flags would make undefined behaviour); every navigation without a click as a bounce (the address bar and back would count); a timer of our own (a navigation in the persona is when a tab to clear through exists); clearing at once (a sign-in that passes through and back would lose its session before the user could use it).

**Amended (after review):** sign-in providers are exempt too, listed as data in the identity pack's `signin.json` (Google, Microsoft, Apple, GitHub, Okta, Auth0 and others, as registrable domains): a silent single sign-on passes through a provider the user is already signed in to without a click, and clearing it would sign the user out everywhere it signs them in.

**Revisit if** a sign-in provider missing from the list is seen losing sessions (add it to the pack), or Chromium's own mitigation starts working (M12).

### D63. Vault export: Renegade's encrypted file under a passphrase, CSV only behind a master password, both to the Downloads folder

M5. Settings › Vault exports every login one of two ways, to a file in the user's Downloads folder (the profile's `exports` folder if Windows names no user folder), named with the time:

- **Encrypted** (`*.renegade-vault.json`): the logins as JSON, sealed with ChaCha20-Poly1305 under `HKDF(salt, Argon2id(passphrase, salt))` at the master password's cost (D61), the passphrase chosen for the file (8 characters at least). The file says its format, version, cost (range-checked on import, as `meta`'s is) and salt; nothing else is in the clear. Renegade imports it again with the passphrase.
- **CSV**, in Chrome's columns (`name,url,username,password,note`), which Chrome, Edge, Firefox, Bitwarden and 1Password import. It shows every password to whoever opens it, so it is offered only with a master password set and given.

With a master password set, both ask for it first. Import takes either kind, and the CSV exports of Chrome, Edge, Firefox, Bitwarden and 1Password by their header row; the same site, username and password is one login.

Rejected: an OS authentication prompt in place of the master password for CSV (the spec's alternative: Windows Hello or a credential prompt needs a UI and FFI of its own, for a rare action; a master password is one setting away); the master password as the encrypted file's key (the file would be no use on another computer without the same password, and changing the password would strand old files); a save dialog (the engine has none for the app's own files; the path is shown instead); the `csv` crate (a 40-line parser with its tests covers the five formats).

**Revisit if** users export without a master password often enough to want the OS prompt, or an export must go somewhere else.

### D64. The breach check: Have I Been Pwned's k-anonymity range, by hand, behind a switch that is off

M5. Settings › Vault's health check also asks, only with its switch on (off by default; the switch's text says what is sent and where, which is the consent), `https://api.pwnedpasswords.com/range/<first five hex characters of the password's SHA-1>` for each distinct prefix, through the engine's fetch (no cookies, ARCHITECTURE §12). The answer lists every breached hash with that prefix and its count; the match is found in the app. Nothing runs in the background: only a press of Check passwords asks, and the answers are kept in memory until the next press. SHA-1 is ring's legacy digest: the service's format, not used for anything else.

The address is a constant in `renegade-app`, as the packs source is: the app's own service, not data about a site, so not a pack (AGENTS rule 4).

Rejected: a check on every save (a network call the user did not start); padding the answers (`Add-Padding`: the engine's fetch sends no headers, and the request is the private part, not the answer's size); the full list downloaded (tens of gigabytes).

**Revisit if** the service changes its terms or format, or the owner wants the address in a pack.

### D76. Local detection: one model-list call per port, families for roles, the seed unchecked

M6 slice 2. Every runtime in the `models` pack is found the same way: its ports on `127.0.0.1` answer `GET /v1/models` (Ollama, LM Studio, llama.cpp, vLLM and the rest all serve it), half a second to connect, three seconds for the answer, all ports at once. A port two runtimes share (llama.cpp and LocalAI on 8080) is asked once and named for the runtime listed first: the user sees a working server either way. A command on `PATH` without an answering server means installed and not started.

- **Roles of an installed model:** the pack's entry of that name, else every entry of its family (the name before `:`), so `qwen3:32b` fits what the `qwen3` entries fit. Names in other runtimes' forms (LM Studio's `publisher/model`) fit nothing until the pack lists them.
- **The seed:** model names, sizes and tier picks were written from what was known in mid-2026, and each entry's `checked` is `null` until someone checks it against the Ollama library. The pack updates monthly (ARCHITECTURE §11), so a wrong pick is fixed without a release.

Rejected: Ollama's own `/api/tags` (one more format, for nothing the model list lacks); a probe per runtime in Rust (rule 4: ports and paths are data).

**Revisit if** a runtime answers its model list only with a key, or not on `/v1` at all.

### D77. The hardware probe reads Win32 and the registry, in the app; the tier is decided in `renegade-ai`

M6 slice 3. The spec named `sysinfo` and the graphics API's adapter list. Neither is in the tree, and `wgpu` or DXGI's COM interfaces are a lot for four numbers. So the app reads them with `windows-sys`, already a dependency: `GlobalMemoryStatusEx` (RAM), `GetDiskFreeSpaceExW` (free disk), the processor's `ProcessorNameString`, and each display adapter's driver key under the display device class (`DriverDesc`, `HardwareInformation.qwMemorySize`, or `MemorySize` on older drivers). FFI stays in `renegade-app` (rule 3); `renegade_ai::Hardware` holds the numbers, and its tier is tested without them.

- **Tier:** the better of the largest GPU's memory and the RAM, against the spec's table, each line counted from nine tenths of it. Integrated graphics report a small carve-out (0 to 2 GB), under the first GPU line, so the RAM decides. GPUs are not added together.
- **Checked on this machine:** an integrated GPU and a 16 GB discrete one, which gives tier 3.

Rejected: `sysinfo` (a new dependency, and no GPU memory); WMI's `Win32_VideoController` (`AdapterRAM` stops at 4 GB); DXGI (COM through `windows-sys`, for the same numbers).

**Revisit if** the registry's stale entries (adapters removed since) mislead a pick: then DXGI's adapters, which lists only those present. And for macOS: unified memory, the spec's tier 3 at 32 GB.

### D78. The managed Ollama: the pack pins the installer's SHA-256; the engine downloads it to a file; Ollama pulls the models

M6 slice 4. The installer is Ollama's `OllamaSetup.exe` from its GitHub release (1.9 GB), so `Engine::fetch` (in memory, 64 MB at most) gains a sibling, `Engine::fetch_to_file`: the same request (no cookies, the shell's context, D22) written to a file as it arrives, with a progress event about every megabyte, and the file removed if it did not arrive whole. The `models` pack pins the release: its address, its SHA-256 (as GitHub's release lists it), its size, the Inno Setup arguments, the program and the uninstaller. `Installer::install` checks the hash before it runs anything, so a changed or truncated file never runs, and a new Ollama release changes nothing until the pack moves to it.

- **The hash, not the Authenticode signature:** the spec said signature. A pinned hash is stricter (only that build runs) and needs no WinTrust FFI. The cost is a pack update for each Ollama release, which the monthly `models` pack carries.
- **Models are Ollama's download:** `/api/pull` on loopback (`OllamaAdmin`, through `ureq`, D75); Ollama fetches from its registry with its own network. Renegade cannot route that through the engine; §12 says so.
- **Uninstall** deletes the models Renegade pulled, then runs Ollama's own uninstaller from the folder Renegade installed to. An Ollama found already installed is the user's, and is never removed.
- **Blocking:** install, uninstall and pull block; the app runs them on a thread of their own, never a CEF thread. Writing the download happens on the thread CEF calls back on, through a buffer.

Rejected: verifying Authenticode with WinVerifyTrust (FFI in the app, and any signed Ollama build would pass); Ollama's zip (no uninstaller, no Start menu entry, and Renegade would have to keep it up to date); downloading models ourselves (Ollama's registry format, for nothing).

**Revisit if** Ollama's installer stops taking Inno Setup's arguments, or GitHub stops listing asset hashes (then the pack's maintainer hashes the download once).

### D79. Cloud providers: the engine's network through a blocking requester; consent per kind in the queue; the key in Credential Manager

M6 slice 5. D75 kept `ureq` to loopback; a cloud provider goes through the engine (D22). The AI queue calls providers on its own thread and waits, and `Engine` is the UI thread's, so the engine gives out a `Requester`: a function any other thread may call with an `AppRequest` (method, URL, headers, body), which starts a CEF URL request on the UI thread (the shell's context, no cookies, as `fetch`) and waits for its answer, whatever the status, 64 MB at most, ten minutes at most. Called on the UI thread it refuses, since that thread has to answer. It stops at a redirect (`UR_FLAG_STOP_ON_REDIRECT`) and answers an error: a redirect would carry the key's header to the address it names. `OpenAiCompat` sends through either `ureq` or a requester; everything above it is the same.

- **Providers are pack data** (the spec's list): base address, and the header and prefix that carry the key (`Authorization: Bearer`, Azure's `api-key`). A provider without a base (Azure's own resource, any compatible server) takes the user's. HTTPS only.
- **Consent per kind** is checked once, in `Queue::submit`, against the kind the job declares (`Job::sends`): page snapshots, screenshots, tab titles, history. A local model needs none. A refused job never reaches the provider or the cache; the feature asks, the app calls `Queue::consent` and saves it.
- **The key** is in Credential Manager like the vault's (D60), one entry per provider, `Renegade AI key <provider>`, refused unless it is one line of printable ASCII (it goes into a header). The keystore trait has no delete, so forgetting writes it empty.
- **Prices:** the cap counts cloud usage at the pack's `defaultPrice` (3 and 15 per million tokens, input and output), on the high side. Per-model prices change too often to seed by hand.

Rejected: an `EngineEvent` for the answer (the queue's thread would need the UI thread to pass it back, through the app's event loop and `browser.rs`); `ureq` with rustls for cloud providers (D22's second network stack); one consent for all content (the spec asks per kind).

**Revisit if** a provider needs streaming answers (the requester returns whole answers), or the keystore gets a delete.

### D80. The AI setup: one section for both pages, background steps polled, the setup as one JSON setting

M6 slice 6. The welcome page and Settings › AI show the same section (`ui/pages/ai.js`), drawn from `aiState`; the app's side is `crates/renegade-app/src/ai.rs`, called from the settings and welcome pages' RPC like the vault's commands. Long steps (detection, install and pull, the key check) run on their own threads and leave their outcome for the next `aiState`, which applies it and saves the setup; the page polls every second while one runs. No push channel to the page and no engine events for it.

- **The setup is one JSON setting** (`ai.config`), not the spec's `ai_config` table: one row, read at start and written whole, needs no migration. Keys stay in Credential Manager (D79).
- **The exit's three steps are the page's**: only the third sends `aiOff`, so a page closed half-way leaves the question open. Once off, the welcome page asks nothing; Settings keeps every road.
- **No queue yet:** the setup builds no `Queue`; the first feature that sends work does, from the setup.
- **Managed install folder:** `<profile>/ai/Ollama`, so what Renegade installed is plainly its own and goes with the profile's removal list. Ollama keeps its models in its own folder (the user's `.ollama`), which removal empties of what Renegade pulled.

Rejected: a page per road (three pages to keep in step for one choice); events pushed to the page (the shell's channel is the shell's; polling one small JSON a second while a step runs costs nothing).

**Revisit if** a step needs cancelling (then a flag the thread checks between pulls), or the setup grows past what one setting holds comfortably.

### D81. The model writes only fixes; Renegade stamps the rest; page content in a block marked by its own hash

M6, before Forge. Rule 9 holds at two points that exist before Forge does. **In:** page content goes to a model only through `renegade_ai::untrusted`, one block whose markers carry the first 16 hex digits of the content's SHA-256. A page cannot know that mark before it is written, so a fake closing marker in the page stays inside the block; nothing in the content is escaped or changed. **Out:** `renegade_recipes::from_model` takes the answer as one JSON object (or one fenced block, which models often write), refuses it if it names who wrote it, which site it is for, when, or any pack-only field (`script`, `account`, `guard`), stamps `forge` and the site that was asked about, and validates the whole. A forge recipe that forgets every cookie or storage entry of its site is refused too: harmless to other sites, but it would sign the user out at each visit.

- **Refused, not overruled:** an answer naming another site or asking for a script is a sign the page talked the model into something; such an answer gets no second chance at being fixed up.
- **Fixtures:** `tests/fixtures/injection/` holds the pages and the answers a fooled model could write, each with the reason it must be refused. Forge's capture and trial will run the same pages.

Rejected: escaping the markers in the content (a page can still spell them some way the escape misses, and the model sees changed text); letting the model write the whole recipe and overwriting its identity fields (it hides that the model was fooled).

**Revisit if** a provider's structured output is used to forbid the identity fields in the schema itself (then both: the schema and `from_model`).

### D82. Semantic recall: titles and addresses, embedded while the address bar is used; a waker for the queue's answers

M6. The history's pages are embedded by title and address (the spec's text gist waits for a way to read pages and the page-content consent), 32 a job, newest first, as background work started when the address bar's text changes and continued as each batch is answered; the vectors are kept in `embedding` for the `embed` model only. Typed text of two words or more is embedded as interactive work; a brute-force cosine scan (`renegade_ai::Index`, normalised vectors, about a millisecond for 10,000 pages) gives up to three pages at 0.5 or more, appended below the rows already shown.

- **Waking the app:** the AI queue answers on its own thread; `Engine::waker` gives a function any thread may call, which posts `EngineEvent::Woken` to the UI thread (the CEF engine's `emit`). The queue calls it after every answer, at submission too, and the app collects what is ready. One mechanism for every AI feature after this.
- **Consent:** each job declares `Kind::History`; a cloud setup without that yes refuses at submission (D79), and embedding stops for the run, as at the cap or on a model error. Nothing retries in a loop.
- **Forgetting:** the history's `Forget` and `Expire` writes delete the vectors of the pages they delete, in the same transaction; in memory, `History::recallable` (kept, not expired, not of a never-suggested site) decides what is embedded and what may be recalled, and a recalled page it refuses loses its vector at once. An expiry now also takes the pages it leaves with no visit out of the history's page map, as the store deletes them (each page's last visit is kept for that).
- **The queue** is built from the setup when first needed and dropped whenever the setup is saved, so a changed model, consent or cap takes effect at once. The month's spending is saved in the setup.

Rejected: an approximate-nearest-neighbour index (a new dependency for histories that a scan handles); embedding at each page load (work for pages never searched, and a request per load); polling the queue from the shell (a timer in the page for an event the engine can post).

**Revisit if** a history's scan passes ten milliseconds, or the gist arrives (then the inputs change and the vectors are made again: the model column would carry a version).

### D83. Triage with AI: the recall index's vectors, a greedy topic pass, names and summaries as one line of text

M6. Triage's topics reuse what recall built (D82): the open tabs go into the same `renegade_ai::Index`, embedded by title and address under `Kind::TabTitles`, and answers come back through the same waker and `Ai::woken`. A tab whose page the history keeps is saved with the history's vectors (the same page, the same input); any other tab's, such as one on a never-suggested site, stays in memory, and a burner's tabs are never sent. Clustering is one greedy pass over the tabs in order: each joins the first topic whose summed vector it is 0.7 alike, else starts one. Names come from the `fast` role and summaries from `think`, as the spec's Roles table says, each as one chat job of untrusted text (`renegade_ai::untrusted`, D81).

- **Answers are text, not code:** a name or summary is cut to one line (after a `</think>` block, which reasoning models write), stripped of quotes, markdown and control characters, capped at 48 or 120 characters, and the shell shows it with `textContent`. Nothing in it is acted on: a name only labels a proposal and, if applied, a trail.
- **Asked while the sheet shows:** embedding and naming start from the shell's state push while the sheet is open, not at every tab change. A set of tabs is named once (by its sorted addresses); the queue's cache answers repeats.
- **Topics before places:** a topic's tabs are in no group by place, so one tab is never in two proposals; the place groups stay for tabs without vectors and for AI off.
- **Summaries at save time:** when a trail is saved, kept in `named_session.summary` (migration 0020). A failure leaves it empty; nothing retries.

Rejected: k-means or hierarchical clustering (a number of clusters to guess, or a dependency, for tens of tabs); one chat job naming every topic at once (one bad answer loses them all, and a changed topic misses the cache); asking names with `think` (slower for two to five words).

**Revisit if** topics come out wrong at the edges (the pass is order-dependent), or the gist arrives (then the tabs' inputs change with the history's).

### D84. Forge: the outline from the page's HTML, the auto trial reused, three rounds on the user's click

M6. Forge runs on what exists. **Capture** reads the live DOM the report already reads (`Engine::page_source`) and cuts it in Rust (`renegade_recipes::outline`): elements with their identifying attributes, link and image hosts, a few words of text, nothing of scripts, styles or the `head`, 24 KB at most; with the page's first 150 requests and Shield's verdicts. **Trial** is the verifier's trial of `auto` recipes (D30): the recipe is saved and applied, the tab reloaded, and the first health report of the next page judges it against the text the page had when Forge started; a failure is taken back by the verifier as for any trial. Each failure (a refusal by `from_model`, or the trial's reason) is told to the model in the next round, outside the untrusted block; three rounds at most. **Fingerprint:** what the recipe acted on, derived by Renegade when the model gives none.

- **The click is the consent** for the site (the spec's per-site consent); the cloud consent for page snapshots is the queue's (D79). There is no automatic Forge, so no "all sites" yet. The pane says where the page goes before the click (rule 9).
- **Never in a burner:** a burner's tab has no button and is refused, since the recipe would name the site on disk and the page would go to a model.
- **The judge is the verifier only:** a recipe passes when the page stays whole and its probes pass. The spec's second question (are the ads gone?) needs the layer-2 heuristics on the new page or a second model call; until then a recipe that does nothing useful can pass, harmlessly.
- **One run at a time**, in the browser's state; the Shield pane shows its status. A closed tab ends it at the next answer.

Rejected: an outline from the page agent (sizes and positions, but a new agent command and a reply channel the agent does not have; worth it when the model needs geometry); an HTML parser dependency (`html5ever`) for a cut-down that a tokenizer of quotes and angle brackets does, on input whose mistakes cost only answer quality; judging on a fresh capture by the model (a second call per round, for the first slice).

**Revisit if** recipes pass without removing ads (then the judge's ad check), or the model needs positions to tell ads from content (then the agent's outline).

### D85. The extension loader: Renegade reads the package; the list is one setting; restart by starting again

M9. D15 settled where extensions live; this is how they get there.

- **The package is read whole, in memory, before anything is written.** A `.crx` (64 MB at most) has its CRX3 proofs checked (RSA and ECDSA through `ring`, every proof must verify, one must be by the key whose hash is the id, as S5 did), its zip read by Renegade's own reader from the central directory (stored and deflated entries only, `miniz_oxide`, already in the tree; no zip64, no encryption; at most 10,000 files and 128 MB unpacked, each entry inflated no further than the size it declares), every name checked (relative, no `..`, no `\`, no `:`, no Windows device name, no part ending in a dot or space, no name twice in any letter case), and `manifest.json` checked (1 MB at most, Manifest V3, a name, a version Chrome accepts, permissions as lists of text). Only then is it written to a fresh folder that is swapped in as `extensions/<id>/<version>/`, with the developer key as `key`.
- **Unpacked folders load where they are** (developer mode), so the developer's edits take effect at the next start, as Chrome's Reload would. Their id comes from the manifest's `key`, or else from the path as Chromium computes it (⚠ not yet compared with Chromium's).
- **The list is one JSON setting** (`extensions.installed`), not the spec's `extension` table: it is read once at start and written whole on each change, and no query needs a table. A removed extension's files, and older versions, are deleted at the next start, before the engine can hold them.
- **Restart to finish:** the app asks the engine to close its window as the user would (the session is saved), and once the engine has stopped and released its profile lock, starts itself again with the same switches and no URLs. Starting the new process earlier would hand over to the dying one (one instance per profile).
- **Personas:** `--load-extension` loads every listed folder into every persona and none into burners (S5). The spec's per-extension "run in chosen personas" is not built: the command line has no per-profile form.

Rejected: the system's `tar` to unzip, as S5 did (another program parsing untrusted input, with no limits of ours); copying unpacked folders into the profile (the developer would reinstall after every edit).

**Revisit if** a runtime install route appears (D15), or per-persona loading is needed (each persona's `Preferences` could disable an extension there; untried).

### D90. One asker: Chromium's password manager and its address and card autofill are off

Owner's request after the release build: two offers to save a password showed at once, the vault's bar and Chromium's bubble. Four profile preferences join `quiet::PREFS_OFF`, set to false on every request context: `credentials_enable_service` (the password manager: its save bubble and its fill), `profile.password_manager_leak_detection` (its leak check, which sends hashed logins to Google), `autofill.profile_enabled` (addresses; the vault's identities fill those) and `autofill.credit_card_enabled` (cards; the vault keeps none yet, and Chromium's card save can offer to upload the card to Google). Each name is in CEF 156's `libcef.dll` and is accepted at start (no "could not set the preference" in the log). `profile.password_manager_enabled`, an older name, is not in that build at all.

Rejected: turning off the password manager by feature flag (the preference is the supported switch and is per profile, so every persona's context gets it); keeping Chromium's card save until the vault has cards (a second asker, and one that talks to Google).

**Revisit if** the vault stores cards (nothing changes here: Chromium's stays off), or a Chromium update renames a preference (the log warns at start).

### D91. "Switch to tab" is removed from the address bar

Owner's request after the release build: "Switch to tab on the address bar is VERY ANNOYING. Let's just remove that." Amends the address bar's list as built in M4 (tabs-and-omnibox.md, The list, rows 1 and 3, and Accounts): a destination open in a tab is a row like any other, and picking it navigates the showing tab (or opens a tab of the row's persona, as before); open tabs that match are no longer listed. Removed outright, not behind a setting: `renegade_nav::OpenTab` and the tab rows are gone, `History::list` no longer takes the open tabs, and `Item` is a destination's row only.

Kept: the "Already open in a tab" pane for links that ask for a new tab (Duplicates), which the owner did not name.

**Revisit if** the owner asks for a way to reach an open tab from the address bar again (a command, `>tab`, would not get in the way of typing).

### D86. Tabs extensions open: hidden at once, taken over at their first address, in the persona whose context they have

M9, the tab half of O16. A browser Chrome makes by itself (`chrome.tabs.create`, `chrome.runtime.openOptionsPage`: S5) reaches Renegade only through `BrowserProcessHandler::default_client`. Its window is hidden as soon as it exists; at its main frame's first address that is not blank (`DisplayHandler::on_address_change`, or, as S5 did, the address 1.5 s after it was made) it is closed and the app gets `EngineEvent::ExtensionTab { persona, url }`, the persona being the one whose request context `is_same` as the browser's. The app opens the URL as a new tab at the end of the list, shown, in that persona. A browser with no address by then is closed. One in the global context (the shell's: extensions load there too, S5) has no persona and is closed with a warning.

⚠ Checked on the fake engine only: that `on_address_change` fires for these browsers, and that their context compares as the same as the persona's, are to be confirmed live at M9's end; the 1.5 s fallback is the path S5 saw work. Also for that check: before D86 every window Chrome made by itself was closed; now one with an address in a persona's context becomes a tab. Confirm nothing else reaches this path past the popup handling: a page's `window.open` and link targets (they go through `on_before_popup`, which opens our own tab), and `chrome://` pages Chrome may open by itself.

Rejected: cancelling the navigation in `on_before_browse` (not seen in S5 for these browsers); placing the tab next to the extension's page (an extension's background has no tab).

**Revisit if** Chromium gives extensions' new tabs to the app directly (`on_before_popup` is not called for them in CEF 156).

### D92. Withdrawn

Withdrawn.

### D87. Chrome Web Store: the listing's address in Settings, Google's proof required, one update check a day, more permissions wait

M9. How store extensions arrive and stay current, now that `--disable-background-networking` stops Chromium's own updater (ARCHITECTURE §12).

- **Install:** Settings › Extensions takes a store listing's address (or the id alone; the id is its last path segment). The package comes from the store's update service (`clients2.google.com/service/update2/crx?response=redirect…`, which redirects to the file on `clients2.googleusercontent.com`) through `Engine::fetch` (D22: no cookies, the engine's DNS and proxy). It is checked as a `.crx` file is (D85), and also must carry a proof by Google's store key (SHA-256 `61f7f2a6…6367cf`, Chromium's `kPublisherKeyHash`; checked against a real store package: it is the ECDSA proof) and must have the listing's id. A `.crx` file that carries Google's proof counts as from the store too.
- **Updates:** for store extensions only, at the first page start after Renegade starts and then every 24 hours while it runs, one request to the same service lists each store extension's id and version and the engine's Chromium version, and gets Omaha's `gupdate` XML back (read by hand: only `appid` and `updatecheck`'s `status` and `version`). A newer version is downloaded and checked the same way, unpacked beside the one in use, and used from the next start. If it asks for any permission or host the version in use does not, it is **held** (`held` in the extension's entry, its folder kept at start) until the user presses Update in Settings › Extensions.
- **Off switch:** Settings › Extensions › Check for updates daily (`extensions.checkUpdates`, on by default). Check now asks once, on the user's click, whatever the switch says.
- The service's address and Google's key hash are constants in Rust, not a pack (rule 4): they are a protocol and a key, like the app's own update key, not a site's quirks.

Rejected: Chrome's own install flow on the store page (it installs outside Renegade's folder, S5); downloading every package daily to compare versions (some are tens of MB); a user-set schedule as the spec planned (a switch and Check now cover it); an **Add to Renegade** button in the address bar, for now (it needs the address bar, which the tray slice changes anyway).

**Revisit if** Google moves the service or changes the key, or extensions from other update services must be kept current (their `update_url` would need its own §12 row).

### D88. Extension popups: an Alloy browser of our own on the persona's jar, measured over DevTools; the tray in the address bar

M9, the popup half of O16. Checked in the app with the S5 probe extension (unpacked, two tabs of one persona, the popup opened by a temporary trigger, its results sent to a local server):

- **"The current tab" is right after all.** In a popup that is an **Alloy** browser of ours (an owned frameless window on the persona's request context, `Engine::open_extension_popup`), `chrome.tabs.query({ active: true, currentWindow: true })` answers the tab the user is looking at, also with the keyboard in the shell when the popup opens, as after a click on its button. `chrome.tabs.getCurrent()` still answers the popup itself (it is a tab to Chromium), which Chrome's real popup does not; few popups ask that. S5's flaw was the Chrome style popup. Storage, the badge and the service worker work there, as in S5.
- **Chrome's toolbar button is not an option.** `BrowserView::chrome_toolbar` exists only for a Chrome style *view*, and Renegade's tabs are native windows, not views (D16); its popups would also anchor to a toolbar we do not show.
- **Size:** CEF's auto-resize (`set_auto_resize_enabled`, `DisplayHandler::on_auto_resize`) never fires for a windowed Alloy browser, shown or hidden. Once the page has loaded the engine asks it over DevTools for its `max-content` width and its height, keeps that within Chrome's limits (25×25 to 800×600 DIP), and puts the window under the button, its right edge at the button's. Measured at load only: a popup that grows later scrolls.
- **Rights:** the popup's client serves none of the shell's pages or RPC; it never leaves its extension's `chrome-extension://<id>/` pages; a web address it opens (a link, `window.open`) becomes a tab of the persona (`EngineEvent::ExtensionTab`) and the popup closes. It takes the keyboard (it may be activated, unlike the address bar's list) and closes when Renegade's window is active again, or by itself.
- **The tray:** each running extension's `action` (title, popup, icon) is read from its manifest when Renegade starts, every path checked to stay in its folder. Pinned buttons (`pinned` in its entry of `extensions.installed`, right-click to pin or unpin) stay in the address bar; the puzzle piece shows the others too. Icons come from `renegade://shell/extension-icon/<id>`, raster images only. No tray in a burner's tab.
- Also confirmed: an unpacked extension's id computed from its path (`id_from_path`) is the one Chromium gives it.

Not yet: badges (S5: read inside the service worker over DevTools), an action with no popup (`chrome.action.onClicked`: its button says it does nothing yet), the popup following a later change of its size.

**Revisit if** popups that change size after loading turn out common (measure again from a `ResizeObserver`), or a popup that needs `tabs.getCurrent()` to be the page turns up.

### D89. Badges and clicks through the extension's worker over the tab's DevTools; Chrome's own context-menu entries; plain words from the manifest's names

M9, the rest of slice 4. Checked in the app with the S5 probe extension (unpacked, popup removed, an `onClicked` listener, a context-menu entry):

- **Badges:** the engine's `extension_worker(view, extension, script)` asks the showing tab's own DevTools session for its browser context (`Target.getTargetInfo`), finds the extension's service worker in that context among all targets (`Target.getTargets`: a page's session sees every persona's), attaches to it flattened, evaluates the script there, and detaches. The tray asks each extension for `getBadgeText` and `getBadgeBackgroundColor` of the active tab of the last focused window when a tab shows and when the showing tab stops loading; no polling. Read back `"42"` and its colour. The text is cut to four characters and stripped of control characters before the shell shows it.
- **Clicks:** `chrome.action.onClicked.dispatch(tab)` exists in the worker (native bindings keep `dispatch` on event objects) and runs the extension's own listener with the tab given; the probe's listener ran with the showing tab and its new badge was read straight after. The tab: every Renegade tab is a window of its own to Chromium (`windows.getAll()`: one `popup` window per tab, each tab active), and the last focused one is the showing tab, as for popups (D88).
- **The identity code leaves extension workers alone:** attaching emits `Target.attachedToTarget` on the tab's session, which `identity` would take for a worker of the page; a `service_worker` at `chrome-extension://` is skipped.
- **Context menus:** Chrome's tab context menu already holds the extensions' entries (command `IDC_EXTENSIONS_CONTEXT_CUSTOM_FIRST` = 49000 to `_LAST` = 50000 in CEF 156, a submenu when an extension has several); `trim_menu` keeps that range and the Chrome command handler lets it through. Seen in the menu model: "Probe entry" as 49000.
- **Plain words:** a table in Rust from Chrome's permission names (identifiers of Chromium, not sites: rule 4 does not apply) to sentences like Chrome's prompt; hosts reduced to their host part in plain characters. The extension's name comes from the checked manifest (control characters out, 75 characters at most), as before.
- **Add to Renegade:** the store's listing address (`chromewebstore.google.com/detail/…/<id>`) is a constant beside D87's update service. The button opens Settings › Extensions at `#add=<id>`, which runs the same store install and question as a pasted address: one place asks.

⚠ For the M9-end hand check: clicking an extension's context-menu entry reaches it (not clickable from a test here); the badge shows on the right tab after switching tabs from the sidebar; a worker Chromium stopped after 30 s idle is not woken by the badge read (its last badge stays until it runs again), and a click on a stopped worker's button does nothing (not seen: the probe's worker was running). **Seen and fixed in D116.**

Also found: an unpacked extension's service worker keeps the script of its first install across restarts, even after its folder's files and version change (the probe's worker still ran the first `sw.js`). D85's "edits take effect at the next start" holds for pages and content scripts, not the worker; to check against Chrome's Reload in M9's end.

Rejected: wrapping `chrome.action.set*` in the worker to get change events (the worker must be caught before its first script, at every start); Chrome's toolbar for badges (D88); our own context menu (Chrome's already merges the entries and carries them out).

**Revisit if** stopped workers make badges stale in practice (wake one with `ServiceWorker.startWorker`, untried), or extensions that need activeTab on a click turn up often.

### D95. Reforge's extractor runs in Rust on the page's HTML; `scraper` selects, `ammonia` sanitises; no frames

M6. A reforge recipe's extractor (`renegade_recipes::Reforge`) is typed: a layout, six named fields (`title` required; `byline`, `date`, `body`, `media`, `next`), `nav` and `drop`; anything else is refused when the recipe is read. `renegade_recipes::extract` runs it on the page's live HTML (`Engine::page_source`, as Forge reads it) with `scraper` (html5ever and Servo's `selectors`): `drop` takes elements out first, text fields take the first match's text or one attribute of a short list, `body` and `media` take every match (one per entry, for a feed or a thread). Each match goes through `ammonia` with a fixed list of tags (text, lists, tables, quotes, code, images, `video` and `audio`) and of attributes (`href`, `src`, `alt`, sizes, `colspan`…), every address made absolute against the page and only `http`, `https` and `mailto` kept; `id`, `class`, `style`, handlers, forms and frames never survive. `render` puts the parts in Renegade's own markup, every piece of text escaped. The page that shows it will run no script (its CSP), so the sanitiser is the second wall, not the only one.

- **In Rust, not in the page:** testable on fixtures without CEF, and the page's scripts never see the extractor. The cost is the DOM as serialised, not as laid out: enough for selectors.
- **Two dependencies on one html5ever:** a selector engine and a sanitiser are solved problems (rule 5). Through `scraper` come Servo's `cssparser` and `selectors` again, newer versions, MPL-2.0 like those `adblock` brings: file-level copyleft, compatible with AGPL-3.0-or-later (D24); D84's tokenizer cuts an outline, where a mistake costs only answer quality, but here what passes is shown to the user.
- **No `iframe`:** an embedded player shows as its text and link until a decision says which players may be framed and how.

Rejected: running the extractor in the page agent (a new agent command and reply channel, and the page's scripts beside it); a sanitiser of our own over the parsed tree (smaller, but sanitising is solved, and `ammonia` has years of others' attacks behind it); model-written HTML (the spec rules it out: the model writes the extractor once, Renegade does the rest).

**Revisit if** sites show empty images (late loading in `data-src` and `srcset`: take those over), or a video layout needs its player.

### D96. Reforge runs as a Forge run: the showing tab's page, the extractor tried on it, kept in the forge recipe; the page has no script

M6. **Rebuild this page without the ads** in the Shield pane (with AI on, or when the site has an extractor; never in a burner's tab) reads the showing tab's live HTML (`Engine::page_source`), not a hidden view: the page is loaded already, under the tab's persona. With an extractor for the page (`Recipes::extractor`: the recipes in use that are on and take the address, the last in merge order) it is rebuilt at once, without the model. Without one, or when it no longer fits, Forge's loop asks the `think` model for one (feature `reforge`, the page's outline as untrusted data, `Kind::PageSnapshots` so a cloud provider needs that consent; the pane says where it goes). The answer goes through `from_model`, must hold only `reforge` (a fix in it would go untried), and its trial is `extract` on the page Forge read: a refusal or a field that matched nothing is the next round's feedback, three rounds at most. The extractor is saved as the site's next forge version **with the fixes of the version in use**, and a later Forge fix keeps the extractor, since only the newest version of a site and origin is used. The rebuilt page lives in memory, one per tab, gone with the tab, at `renegade://reforge/<128-bit random token>?from=<original>`: a public host (tabs load it), with a CSP of its own (`PageResponse::csp`): no script, no frames, no forms, no base, images and media over `https` only, no referrer. A token that is gone (after a restart) answers a page that says so, with the original's link if `from` is a web address.

- **No hidden view:** one more browser per rebuild, for a page the user is looking at. The hidden view is for links followed through the extractor and for Upkeep.
- **No RPC on the page:** "Show original" and every link are plain links; the page has no rights beyond showing itself.
- **One forge recipe holds both:** a separate origin for extractors would change the store's and Settings' model of origins for one field.

Rejected: rebuilding in the original tab's DOM (the site's scripts run beside it, and the point is that they don't); a `data:` URL (no CSP of ours, and a page could open the same); keeping rebuilt pages on disk (they are the user's browsing; memory is enough to go back to).

**Revisit if** rebuilt pages should survive a restart (then a store with the session's other state), or links should open rebuilt (then the hidden view).

### D97. Reforge slice 3: the offer when Forge gives up; links open rebuilt after the original loads; the extractor's fingerprint is its required fields

M6. **The offer:** a Forge run that finds no fix in three rounds ends with "This site can't be cleaned. Rebuild it without the ads?", beside the pane's Rebuild button. That is the one sign of a site that can't be cleaned that Renegade has today; the verifier's (a page that dies without its ad scripts at the bottom of the ladder) can offer it later. **Links:** a tab that leaves a `renegade://reforge` page for an address of a site whose extractor takes it (not the page's own `from`, which is Show original; not in a burner) is marked; when that page has loaded, its HTML is read and rebuilt with the extractor, as a Reforge run that may not ask the model. The click on Rebuild is the consent to send a site's page to a model; following a link is not, so a page the extractor no longer fits stays as it is. Each tab keeps its last 10 rebuilt pages, so Back works. **Fingerprint:** an extractor's fields that are not optional, added to the forge recipe's fingerprint, for Upkeep to check.

- **No hidden view yet:** the original shows while it loads (it ran under Shield as any page does), then the rebuild replaces it. A hidden view per link is a browser per click for a flash the user already accepts on the first rebuild.

Rejected: rewriting the rebuilt page's links to a `renegade://reforge/go` address (a page anywhere could link there, and the rebuilt page's links would no longer be the site's); asking the model on a link (one call per page, which the spec rules out).

**Revisit if** the flash of the original is a problem (then the hidden view), or Back to a rebuilt page older than 10 is common.

### D98. Upkeep finds drift on the user's own visits: the fingerprint as the verifier's probes; three pages in a row; the re-ask is a click

M6. An AI fix's fingerprint (`renegade_recipes::fingerprint`: its selectors, an extractor's required fields) is added to the site's probes when the recipes are given to Shield, as `match` probes, which only the app makes (not recipe vocabulary). The page agent answers them with the verifier's other probes once the page settles: a selector counts when it is in the DOM, hidden or not (Shield hides ads, it does not take them out), or when a recipe step found elements for it (a `remove` step leaves nothing to find). The app takes `match` failures out of the verifier's: they never fail a trial or reach the ledger. A page missing more than half the selectors is a miss; three pages in a row mark the fix drifted (by recipe id, so a new version starts clean); a page that matches clears it. The Shield pane says "This site's fix stopped working. Fix it again?" over the Fix and Rebuild buttons, whose click is the consent, as for the first fix (D84, D96). Drifted ids are one setting (`upkeep.drifted`), shown in Settings › Shield › Site fixes, the report.

Amended (M6 fix): an extractor's field selectors count toward the fingerprint only on the pages its `matches` patterns take (the rule Reforge uses, `Recipes::upkeep` with the page's address). On any other page of the site they are left out of the count, so a home page an article extractor does not apply to cannot drift the fix. A fix with no patterns takes every page, as before.

- **More than half, three pages:** a site's pages differ (a home page has no article body, an ad slot comes and goes); one page missing one selector is not a change of site. A redesign renames most classes at once.
- **No burner:** nothing counted, nothing kept.
- **No hidden view, no schedule:** loading the user's sites unseen is new traffic (rule 10) and checks a page the user doesn't see (no sign-in, a fresh persona). The user's visits are free and are the pages that matter.

Amended (D148, the owner's "build what's left", 2026-11-28): the schedule and its hidden view are built, **off by default**, behind one switch in Settings › AI and a row in ARCHITECTURE §12. The hidden view loads the site's latest page in the persona it was visited in, not a burner, so the page is the one the user sees.

Rejected: checking in Rust on `Engine::page_source` (a round trip per page, and an element a step removed is gone from the HTML); `present` probes (they require visible elements, and a hidden ad is the fix working); drift on the first miss (false alarms on every page that is not like the one the fix was made on).

**Revisit if** drift is missed because a fingerprint shares selectors that survive a redesign (then weigh them), or the user wants fixes repaired without a click (then the background re-ask, local AI or the snapshot consent, off by default).

### D99. What was sent to the AI: noted by the queue, logged by the app for 7 days in a setting; no content; burners send nothing

M6. The queue is the one place every job reaches a model, so it notes what it sends: the feature of the job with the model now (`Queue::running`, for the indicator; the waker also fires when a job starts), and for each job that reached the model its feature, kind (`Kind`), time, the bytes of text sent and the cost at the provider's price (`Queue::take_sent`). The app takes the notes on each wake, adds where they went (`Ai::destination`), and keeps them in the setting `ai.sent`: 7 days, at most 1000 lines. The shell's top bar shows "AI · this computer" or "AI · *provider*" while a job runs. Settings › AI › What was sent lists them, newest first, with a Clear button.

- **Metadata only:** the log is about the user's browsing too; a size and a kind say enough to check the consent was kept.
- **Burners:** the only path that sent a burner's data was the typed text for history search; it no longer runs in a burner's tab ("nothing of a burner reaches the disk or a model", as Forge already did), so the log never has a burner's line.
- **A setting, not a table:** a week of lines is small, read whole and never searched; no migration.

Rejected: the app timing jobs itself (it does not know when a job leaves the queue, or a cached answer from a sent one); logging in the provider (the local and cloud providers would each need it).

**Revisit if** the log needs searching or a longer life (then a table), or a provider bills unanswered calls (then their input at its price).

### D105. Upkeep's re-ask without a click: a switch in Settings › AI, off by default; Forge in the background on the drifted site's page, once a site a run; tried on the next page

M6. The setup gets `reask` (in `ai.config`), switched in Settings › AI with one dim line saying the page's outline goes to the AI on this computer or to the provider by name. It counts only with a local model, or a cloud provider with the `PageSnapshots` consent (`Ai::may_reask`); without that consent the switch is disabled and says why. When the verifier sees a page of a site whose AI fix is drifted (D98), and nothing else is running, Forge starts on that tab as a background run: its jobs are `Priority::Background`, so the queue stops them at the spending cap. Its trial is the site's next page (the `after` mark of an `auto` trial), not a reload. A click on Fix replaces a background run. Each site is re-asked once a run of the app (`reasked`), so a fix that fails three rounds does not ask again on every page.

- **On the user's own page, not a hidden view:** no new traffic (rule 10), and the page is one the user is on, signed in.
- **No reload:** a page reloaded under the reader, unasked, is worse than a fix a page late.
- **Fixes only:** a rebuild replaces what the user sees; it stays a click, and a drifted extractor is written again on the next Rebuild (D97).
- **The consent reused:** the re-ask sends what a Fix click sends, to the same place, so the page-snapshot consent covers it; the switch is the yes for doing it unasked.

Rejected: re-asking on the drifting page only (missed when another run is under way, and never after a restart, since drift is kept); a per-site switch (one switch is enough until someone wants it per site).

**Revisit if** users want it on for some sites only, or a background run blocking clicks on other sites matters (then a queue of runs).

### D106. Hints: two moments in the Shield pane, once a run each, AI off; "Don't show again" kept in `ai.config`

M6. ai.md's exit leaves "a one-line hint at the moments AI would have helped". Two moments, both on a web page: the user reports that an ad got through (the report form's "An ad got through"), and the verifier's loop guard gives up on a page ("needs attention", reloaded twice). With AI off or not chosen yet (`Ai::hint_wanted`), not in a burner's tab, and not yet this run, the hint shows as one dim line in the Shield pane and the report form: "Ads got through here. AI could write a fix." or "This page can't be fully cleaned. AI could fix it.", with *Enable* (Settings › AI) and *Don't show again*. It stays on its tab's page and goes when the tab moves on or either answer is clicked. "Don't show again" adds the hint's id to `dismissed` in `ai.config`. The ids and lines are in `crates/renegade-app/src/hints.rs`.

- **Rare by rule:** each hint at most once a run; no pop-up, no badge, nothing outside the pane the user opened.
- **In the pane, not on the page:** the moment is about Shield, and the user is already looking there when they report an ad.
- **Burners:** a burner's tab never reaches a model, so the AI could not help there.

Rejected: a hint on every failed probe (too often: the ladder fixes most), a hint for the `broken` report (Forge fixes ads; a broken page is Shield's ladder's), a Settings list to bring dismissed hints back (switching AI on makes them moot).

**Revisit if** the owner wants more moments (triage at many tabs, history search), or a reset for dismissed hints.

### D107. Forge's leftovers: the offer at the hints' moments, the ad check by the fix's own fingerprint, a stale extractor dropped

M6. **The offer** (shield.md, layer 4): the two moments of the hints (D106), an ad reported and a page the verifier gave up on, show with AI on as "Ads got through. Let the AI study this site?" (or "This page can't be fully cleaned. …") in the Shield pane and the report form, with **Let the AI fix it**, which starts Forge on that tab. Each time, not once a run: the AI can act on it. Never in a burner's tab. **The ad check** (recipes.md, Judge): a Forge fix on trial fails when none of its fingerprint's selectors (the extractor's fields aside) found an element on the trial page, hidden or not, read from the `match` probes Upkeep already sends (D98); the next round is told "none of its selectors found an element on the page, so the ads stayed". A fix of network rules only is not judged so. **The extractor:** Fix on a site whose AI fix drifted drops the old extractor when it no longer takes the page Forge read, so the new fix is not born drifted; the next Rebuild writes another (D97).

- **The fix's own selectors, not the model on a fresh capture:** the capture is the page's HTML, where elements Shield hid by stylesheet look the same as shown ones, so the model cannot tell whether the ads are gone. Asking would cost a round's worth of tokens for an unsound answer.
- **Not layer 2's heuristics:** they hide what they detect, so on the page nothing they know stays visible; a looser detector than the hider would fail good fixes.
- **"None matched", not "half":** the first look is two seconds after load, before late ad slots come; a fix that matched nothing at all is the hallucinated kind small models write.

Rejected: a visible-ad probe in the page agent with generic ad patterns (false positives on class names like `head-` and `load-`; a pack of patterns can follow if this check proves too weak).

**Revisit if** fixes pass that leave ads visible: then a probe for visible elements the user pointed at (the report), or a screenshot to the `see` role.

### D108. Embedded players in a rebuilt page: a link to the player, for the hosts a pack names; no frame

M6. A rebuilt page frames nothing (D95, D96). An `<iframe>` in the page Reforge reads whose address is on a host of the `shield-core` pack's `players` (in `recipe-limits.json`; the host or a subdomain, `http` or `https`) becomes a link in the same place: **Play on youtube.com**, styled as a card. With `embed` and `open`, a frame whose path starts with `embed` links `open` and the rest of its path, the player's own page (`youtube.com/embed/ID` opens `youtube.com/watch?v=ID`); without, the frame's own address. Any other frame goes, as before: on news pages most frames are ads. `<video>` and `<audio>` stay (with controls, as before) and now keep their `<source>` children (`src`, `type`), so a video given by its sources still plays. At most 20 players a page. The link is put in after the sanitiser: a private-use mark holds the frame's place through `ammonia`, then gives way to Renegade's own markup with the address escaped. A page that writes the mark itself gets one of its own player links, or the character.

- **A link, not a frame:** the safest form that works. A sandboxed `<iframe>` would need `frame-src` for the players in the page's CSP and `allow-scripts` for any player to run, and loads the player's trackers the moment the page shows; a click-to-load frame needs script or a named-frame target, more surface for the same video. The link opens the player as any page, under Shield, when the user asks for it.
- **The player's own page:** an embed URL opened by itself often refuses to play (YouTube's embeds want the embedding page as referrer, which a rebuilt page never sends); the pack says where each player's own page is.
- **Hosts in a pack (rule 4):** which hosts are players is data that changes with the web. A pack from before this decision has no `players`: no frame becomes a link.

Rejected: a frame for allow-listed hosts (above); keeping every frame as a link (ad frames would become "Play" links); the link appended after the match (the video would leave its place in the article).

**Revisit if** users want the video played in the rebuilt page (then a sandboxed frame for the pack's hosts, after a click, with its CSP), or lazy frames (`data-src`) leave players out.

### D109. Reforge's offer from the verifier's sign: "Rebuild it without the ads?" when the loop guard gives up and the page can be rebuilt

M6. The verifier's sign that a page can't be cleaned is its loop guard giving up ("needs attention", reloaded twice), the moment of the "clean" hint (D106) and Forge's offer (D107). When that page can be rebuilt (AI on, or the site has an extractor that takes it; never in a burner's tab), the line in the Shield pane and the report form says **"This page can't be fully cleaned. Rebuild it without the ads?"** with **Rebuild**, which rebuilds the page as the pane's Rebuild button does (D96); with AI on, **Let the AI fix it** is beside it. Each time, like Forge's offer: something can be done. With AI off and no extractor, the hint stays as it was. The ids and lines are in `crates/renegade-app/src/hints.rs`; the shell's `hint` RPC takes `rebuild`.

- **One line, two answers:** the user picks a fix (the site stays itself) or a rebuild (the page in Renegade's layout); neither is chosen for them.
- **The click is the consent:** a rebuild without an extractor sends the page's outline to the model, as the Rebuild button does (D96); the pane already says where.
- **No hidden view:** the page is loaded already; loading it again unseen is new traffic (rule 10), rejected for Upkeep in D98.

Rejected: rebuilding by itself when the verifier gives up (a rebuild replaces what the user sees; it stays a click, D105); the offer for an ad reported (Forge answers that one, and the page may be fine otherwise).

**Revisit if** other signs come (a page that dies without its ad scripts, a low-text page against a site baseline): they become moments of the same hint.

### D100. Shield before extensions: the engine already orders it; nothing new in Rust, a recorded check instead

M9. The spec's order of authority ("Shield runs first and last; extensions can block more, never less") needed no new mechanism. Checked live on Chromium 156 with a fixture extension (`tests/fixtures/extensions/shield-first`, recorded results in its README):

- Shield's check hangs on the persona's request context (station 2), which CEF asks **before** an extension's `declarativeNetRequest` and `webRequest` see a request. A request Shield cancels is refused even when an extension's `allow` rule (priority 100, plus `allowAllRequests`) names it, and the extension's `webRequest` observer never sees it.
- CEF asks the request context again for a **redirected** request, a server's or an extension's `declarativeNetRequest` redirect: one to an address Shield blocks is refused (the observer sees the new address, then the refusal).
- An extension's **own** requests (its service worker's `fetch`) come through the same check, with no tab and the `chrome-extension://` origin as the initiator; Shield takes that origin for the page, as for any worker, so third-party rules apply.
- A blocking `webRequest` listener registers in a Manifest V3 extension, but its answer is ignored outside a policy install, and Renegade installs nothing by policy; the loader refuses Manifest V2 (D85).

So the Rust change is a test that Shield blocks an extension worker's request, and the fixture for running the live check again.

Rejected: a second Shield pass on responses to catch "un-blocks" (there is nothing to catch: an extension's rules run after Shield's); removing `declarativeNetRequest` `allow` rules from extensions (they only override the extension's own blocks, and Renegade does not edit extensions).

Not checked (⚠): header edits. An extension's `modifyHeaders` could put back a header Shield took off (a `Referer`, a cookie), since header changes are not refusals; the order between CEF's header changes and an extension's is unknown.

**Revisit if** a Chromium update moves CEF's request handler after the extension proxies (the fixture shows it), or Renegade ever installs extensions by policy.

### D93. The store's own Add to Chrome asks Renegade: the page agent replaces `webstorePrivate`'s install calls

Owner's hand test (2026-11-27): the store's **Add to Chrome** showed Chrome's own "Add extension?" dialog, then failed with "installation is not enabled"; Renegade's own routes (D87, D89) went unnoticed. Checked live on Chromium 156: the store page has `chrome.webstorePrivate`; `beginInstallWithManifest3` opens Chrome's dialog, nothing of Renegade's sees it, and the engine (D15's `--disable-extensions-except`) refuses the install. The binding is added after CEF's `on_context_created`, where the agent runs, but before the page's scripts, and it is writable.

So the page agent gets a part for the store (`crates/renegade-app/src/store.js`): in a microtask and again at `DOMContentLoaded` it replaces `beginInstallWithManifest3` and `install` with a function that sends `store.install` with the id and answers `user_cancelled`. The app opens Settings › Extensions at `#add=<id>`, the same check and question as **Add to Renegade**, only for a tab's top frame showing that listing. Only the store has `webstorePrivate`, so the script names no site (rule 4). Checked: uBlock Origin Lite installed this way, keeps its store id, and runs after the restart. **Add to Renegade** gets the accent colour. A `.crx` in the downloads list opens the same file check.

Rejected: letting Chrome's installer run (it installs outside Renegade's folder and checks, D15); a store-page selector for the button (site data, and the API is the stable part).

Not covered (⚠): a link straight to a `.crx` is taken by Chromium before any download reaches Renegade's handler (seen: no `on_before_download`); Save link as reaches the list.

**Revisit if** the store stops calling `webstorePrivate` or Chromium makes it read-only.

## Open questions

| # | Question | Owner | Needed by | Notes |
|---|---|---|---|---|
| O4 | **Mobile engine.** Android system WebView (no extensions, less interception) or GeckoView (WebExtensions, bigger)? | M13 | Start of M13 | Closed by D151: GeckoView ([S11](spikes/S11-android-engine.md)). |
| O8 | **Persona-shared extensions.** Extensions are per Chromium profile, and each persona is a profile, so an extension's own data is per persona. A password-manager extension would need signing in once per persona. | M9 | M9 | Only a Chromium fork could share one extension instance across storage jars. |
| O10 | **House ad target**: the URL and wording. | Owner | M10 | Closed by D152: no house ad, nudges only. |
| O11 | **Where the update tree lives.** The updater cannot download assets from a private repo without a token, and a token must not ship in the client. Since D168 the repository is public, but its release assets have no folders, and the update tree has `files/` and `patches/`. | M8 | M8 | Closed by D169: the release tool writes the tree flat, as release assets, and the built-in source is the repository's GitHub releases. |
| O12 | **Editing response headers.** CEF cannot change the headers of a response that came from the network (spike S2). Refusing cookies and adding a content security policy have other routes. Does anything else need it (header-removal filter rules, for example)? | M2 | M2 | If yes: a handler that fetches and replays the response, for rule-named URLs only, or a CEF patch in M12. |
| O16 | **Extension popups.** Settled: tabs extensions open (D86); popups in an Alloy browser of ours, where "the current tab" is the shown tab (D88). Left: `chrome.tabs.getCurrent()` in a popup answers the popup. | M9 | M9 | Closed by D86 and D88. |
| O24 | **Where the on-device translator's files come from** (D177). Mozilla's attachments host (`firefox-settings-attachments.cdn.mozilla.net`) answers 406 to any user agent with "Chrome" or "AppleWebKit" in it, which the engine's network sends; with "Renegade" or Firefox's it answers. Options: a copy of the files (MPL-2.0) on a host of Renegade's, such as the packs repository's GitHub releases (about 1.8 GB for 93 pairs, packed), its address in `models.json`; or the app's own user agent on these downloads. | Owner | Before a release with D177 | Closed by D178: Renegade's copy on the packs repository's releases. |
| O21 | **Consent or pay.** Many European sites answer a refusal with a wall that asks for consent or a subscription: 7 of the 30 pages of M2's acceptance run (20 Minutes, la Repubblica, MARCA, NU.nl, Chefkoch, Marmiton, gutefrage), and The Express after InMobi Choice. Cookie Monster refuses and never accepts, so these pages stay unusable, sometimes on a page of their own (20 Minutes sends the tab to its subscription page). What should Renegade do there? | Owner | M2 exit | Options: (a) hide the wall where the page is underneath (most of them; not 20 Minutes or NU.nl's separate gate), with the scroll unlocked, as the last resort does for banners nothing handled; (b) an "accept on this site" the user chooses per site, with Shield still blocking the ads and trackers the consent would allow; (c) say so in the panel and let the user pause. Recorded: the `tests/fixtures/shield/` fixtures of those pages. |

---

## Facts checked while planning (November 2026)

Recorded so later agents know what was verified and what was assumed.

- `cef` crate (tauri-apps/cef-rs): `156.7.0+156.0.31` on crates.io; targets Windows, macOS, Linux on x64 and ARM64; ships tools to fetch CEF binaries and bundle apps. The Views and request-context bindings were complete for everything spikes S1 to S4 needed (see below).
- CEF extensions: the old Alloy runtime never gained Chrome extension APIs; support exists in Chrome-style browsers, loaded through the request context. A forum answer says some Chrome UI must be visible. **Not checked** against CEF 156. Whether Chrome Web Store installs work is unknown. Spike S5.
- Servo: publishes an embeddable `servo` crate (since April 2026) and has WebGL and WebGPU; no extension API found.
- Chrome's Manifest V2 phase-out is complete; extension support means Manifest V3.
- Crate versions seen: `adblock 0.13.6`, `zstd 0.14.4`, `bidiff 1.0.0`, `qbsdiff 1.4.4`, `fastcdc 5.0.0`, `rusqlite 0.43.0`, `ed25519-dalek 3.0.0`, `keyring 4.2.0`, `sysinfo 0.40.4`. Pin exact versions when each crate is first added.
- ArtCraft: a free, open-source suite of creative apps, launched October 2026. Updated 2026-11-24: <https://getartcraft.com/apps> (the URL is the owner's) lists 17 "Craft" apps under permissive licences, from image, vector, video, PDF, layout, audio and 3D-material tools to word processing, slides, spreadsheets and CAD; most are in development or early alpha. The nudge targets are in [specs/nudges.md](specs/nudges.md).

## Facts checked by spikes S1 to S4 (November 2026)

Each line is a result of running code on Windows 11 x64 against `cef` `156.7.0+156.0.31` (Chromium 156). Details, API names and measurements are in [docs/spikes/](spikes/).

- **S1, confirmed:** a Rust program opens a CEF Views window with a browser view; WebGPU and WebGL are hardware accelerated. The `cef-dll-sys` build script downloads CEF (175 MB archive, about 406 MB of runtime files beside the executable) and needs CMake and Ninja. First build 2 min 19 s including the download.
- **S1, new:** without a Windows application manifest in the executable the GPU process dies and rendering silently falls back to software. With the sandbox on Windows the app must be a DLL loaded by CEF's `bootstrap.exe`.
- **S2, confirmed:** block, local stand-in, redirect, request-header edits, cookie filtering, body rewriting (buffered or streaming, on decoded bytes), asynchronous verdicts from any thread, host resolution through the engine.
- **S2, refuted:** "edit response headers". Not possible for network responses: the callback's response is read-only, and DevTools `Fetch.continueResponse` is accepted but its headers are discarded. See O12.
- **S2, measured:** a declined request costs nothing measurable; an attached handler adds about 0.2 ms per request; time inside Rust is 2 to 13 µs; the DevTools `Fetch` domain adds about 0.37 ms to every request while enabled.
- **S3, confirmed:** one `RequestContext` per persona isolates cookies, localStorage and IndexedDB; a context with a directory survives a restart; an in-memory context leaves nothing on disk, and in-memory contexts are separate from each other.
- **S3, refuted:** the layout `profile/personas/<id>/`. A persona directory must be a direct child of the engine's `root_cache_path`; a deeper one is accepted and silently kept in memory. The layout is now `profile/engine/<id>/`.
- **S3, new:** a view cannot be created on a context before `on_request_context_initialized`; a window hosts at most one Chrome style browser view (O13, settled by D16); CEF installs registry-registered Chrome extensions into every profile (O14).
- **S4, confirmed:** the renderer hook (`on_context_created` + `V8Context::eval`) runs a script before any page script in main frames, same-origin and cross-site iframes, `srcdoc` and blank iframes. DevTools `Emulation` overrides for client hints, locale, time zone, geolocation, CPU count and screen size work through the browser host, and the geolocation prompt reaches our own handler.
- **S4, corrected:** overrides do not cross process boundaries by themselves (each cross-site iframe and worker must be sent them again), and workers need two injection routes combined. Request rules must sit on the request context, because worker requests never reach a tab's handler. Remaining gaps: O15, settled in M3 by D41.
- **Binding hazards worth knowing:** a panic in a callback aborts the process; a DevTools message must not be answered from inside the observer callback; `urlrequest_create` must not be called directly inside `ResourceHandler::open`; `CefStringList::clone()` of a borrowed list is empty; `execute_dev_tools_method` and hand-numbered messages must not share ids.

## Facts checked by spikes S5 to S8 (November 2026)

Same setup as above. Details in [docs/spikes/](spikes/).

- **S5, confirmed:** Manifest V3 extensions load with `--load-extension` into every persona (not burners) and run with no Chrome UI: service worker, content scripts, storage, tabs, scripting, declarativeNetRequest, messaging, options page. A Chrome Web Store CRX3 (uBlock Origin Lite) verifies with `ring`, unpacks, keeps its id with a `key`, and blocks ads.
- **S5, new:** `--disable-extensions-except` keeps registry-registered extensions out completely (O14 settled, D15). Tabs opened by extensions go to Chrome's own window and reach the app only through `default_client`. In Alloy style views extensions run but the tab APIs do not see the tab. No runtime install: `Extensions.loadUnpacked` and `Target.attachToBrowserTarget` are refused.
- **S6, confirmed:** `renegade://` served by a scheme handler, rpc by `fetch` (about 0.7 ms per round trip), events by `execute_java_script` (within 1 ms), overlays above the shell. With `DISPLAY_ISOLATED` the engine refuses every way a web page tried to reach the scheme.
- **S6, refuted:** "tab views on top of the shell view". A Views window takes one Chrome style view ever, and only before any Alloy view. Several Chrome style tabs work as native child windows; overlays above them must be owned windows (D16). The shell's requests carry `Origin: null`.
- **S7, measured:** VP8, VP9, AV1, Opus, Vorbis, MP3, FLAC and WAV play; H.264, HEVC, AAC, AC-3, ALAC do not. YouTube plays (AV1), Vimeo and Twitch fail. Instagram (checked later, signed out) fails too: its reels are progressive MP4s with H.264 and AAC, so the video stays black and silent with Shield paused or not. Widevine 4.10.3112.0 (22 MB) arrives from the component updater on request and then works with VP9 only.
- **S8, confirmed:** `Storage.getUsageAndQuota` and `Storage.clearDataForOrigin` work per origin and per persona, for storage and for cookies separately.
- **S8, refuted:** O5's candidate. `Clear-Site-Data: "cache"` clears one site only when a real server sends it; from a CEF stand-in or `Fetch.fulfillRequest` it does nothing (D17). Chromium records every visit in its own per-persona `History`; `history.saving_disabled` could not be set (O17).
- **Picture tooling:** `PrintWindow` cannot see Chromium's content; Windows Graphics Capture of the window handle can. Fully covered windows stop painting.

## Facts checked in M1 (November 2026)

The first M1 slice built D16 for real. Details in [S6, "Found in M1"](spikes/S6-shell-ui.md#found-in-m1-native-tab-windows-in-practice).

- **Confirmed:** several Chrome style tabs as native child windows of one Views window, shown and hidden as the user switches; Ctrl+W closes one tab alone; closing the window ends the process in under half a second; `on_pre_key_event` sees app shortcuts in Chrome style tabs and in the Alloy shell; an empty `--disable-extensions-except` keeps registry-registered extensions out; the embedded manifest keeps the GPU process alive.
- **Corrected:** placing tab windows through `display_convert_screen_rect_to_pixels` (S6's recommendation). `View::convert_point_to_screen` leaves out the window frame; placement now multiplies client DIP by the display's scale. ARCHITECTURE §9 says so.
- **New:** keyboard focus between Views and native tab windows does not take care of itself (Views keeps the shell as its focused view, so the shell's page never hears that it lost focus; CEF focuses a new tab window as it shows it; activation hands focus to the shell). The engine fixes all three and reports focus to the app itself; D16's "revisit if focus cannot be made right" is not triggered. Clicking the shell and Tab-key traversal were not yet checked with real input.
- **New:** a persona directory named `Default` in any letter case collides with Chromium's own profile in the engine root: a Chromium error dialog and no tabs ([S3](spikes/S3-personas.md)).
- **New:** Ctrl+T in a Chrome style tab makes Chrome open its own window; `default_client` closes it after it has briefly taken activation. Filtering Chrome commands is still to do.
- **Shell UI v0 (second slice):** the S6 bridge works as built: `fetch("rpc/<command>")` from `renegade://shell/` (same origin, no CORS), answered asynchronously on the UI thread, events back through `renegade.dispatch`. Public pages for tabs (`renegade://newtab`, `renegade://test`) are served by handlers registered by domain on the tab context only; with `DISPLAY_ISOLATED` a `data:` page's fetches (including a `no-cors` POST to the RPC), scripts and frames to `renegade://` are all refused by the engine before any handler runs. `CommandHandler::on_chrome_command` refuses every Chrome command not on an in-tab list, so Ctrl+N and the like do nothing; `cef_id_for_command_id_name` is exported by libcef but missing from the `cef` binding, so it is declared by hand.
- **Clicks that move focus (PR 4 hand test):** every click that moved keyboard focus between the shell and a tab needed a second click. Two causes, both "something moves under a click in progress": the shell rebuilt its tab list on a state push triggered by the focus change, and a `WH_MOUSE` hook (plus the activation restore) moved Win32 focus between mouse down and mouse up. Fixed by pushing only changed state, updating the tab list in place, letting the shell page ask for the keyboard after its click lands, and never restoring focus on activation while a mouse button is down. The hook is gone.
- **The window frame (PR 5 hand test):** the window could not be resized, maximized or minimized, and flashed black while dragged. **New:** the `cef` binding answers 0 or false for every delegate method a handler leaves out, where CEF's C++ default may be true (`CanResize`, `CanMaximize`, `CanMinimize`); every such method of our handlers is now written out, and a new handler must be checked the same way. The flash came from placing every tab again and calling `was_hidden(false)` on every window move; a tab is now placed only when its rectangle or visibility changes. The flash itself could not be reproduced in screen captures, before the fix or after. **New:** the window's hit test (`WM_NCHITTEST`) reports the caption buttons narrower than Windows draws them; clicks follow the drawn buttons, and so does Windows 11's snap layouts menu (checked in PR 11). Details in [S6, "The window frame"](spikes/S6-shell-ui.md#the-window-frame-m1-third-slice).
- **Everyday basics (fourth slice):** Chrome style does most of it by itself in a native child window: the find bar, zoom per site, the dialogs, permission bubbles (for `renegade://test` too), the file chooser and the print preview appear attached to the tab and work (D19). **Corrected:** page full screen and F11 resize the tab's own window to the screen, over the shell; the engine now puts the window in full screen and places the tab again. **New:** DevTools takes the tab's client and was taken for the tab (fixed with `on_before_dev_tools_popup`); every download popped up Chrome's download bubble (turned off with the `download_bubble.partial_view_enabled` preference); `CanDownload` must be written out; the binding passes an empty `CefString` out-parameter as a null pointer and CEF refuses `set_preference` then; `renegade://` files download only when sent with `Content-Disposition: attachment` (a link's `download` attribute does nothing, Save link as is greyed out) and view-source of them is blank; per-site zoom reaches the disk about ten seconds after a change, so a change just before closing is lost. **Corrected:** a tab whose "Leave site?" was answered with Cancel could not be closed again, nor the window (the engine skipped repeated close requests; nothing reports the Cancel); every request now goes to Chrome. Finished downloads carry the mark of the web. Details in [S6, "Everyday basics"](spikes/S6-shell-ui.md#everyday-basics-m1-fourth-slice).
- **No phoning home (fifth slice):** an idle capture of the stock engine (net log plus Windows' view of the processes) showed the component updater (`update.googleapis.com`, downloads from `edgedl.me.gvt1.com`), network time, Safe Browsing list updates, the translate ranker model, Google's AI mode eligibility check and a preconnect to `www.google.com`, a connection to a Cast device on the local network with mDNS sockets, and proxy auto-detection (WPAD). All but WPAD are now off (D20). **New:** `--disable-component-update` leaves the on-device model manifest registered and updating; the component updater accepts `--component-updater=url-source=`. Net log "UDP connects" to a public address on 443 are Chromium's IPv6 reachability check, which sends no packet. Spellcheck on Windows uses the system spell checker and downloads nothing. Chromium writes `chrome_debug.log` (page console output with URLs) beside the profile and `debug.log` beside the program unless its log is disabled; disabled, its subprocesses still get a handle to the file, so the file is now the null device, and page console messages are marked handled (`DisplayHandler::on_console_message`). In a few runs some media warnings still reached `chrome_debug.log`, from a process not identified; no page content or address was among them.
- **The program folder's permissions (sandboxed release build):** confirmed that Chromium's AppContainer services start only if the AppContainer may read and execute the program. From a plain folder they fail with "Sandbox cannot access executable": the on-device model service, which Chromium starts by itself 180 s after start (and then records the failure until its version changes), and WebXR's device service, so immersive WebXR sessions cannot work (rule 8). Granting read and execute to Chromium's `chromeInstallFiles` and `lpacChromeInstallFiles` capabilities, as Chrome's installer does, fixes both. `scripts/build-sandboxed.ps1` now sets it; the installer must (M8). Granting the ALL APPLICATION PACKAGES and ALL RESTRICTED APPLICATION PACKAGES groups also works, but lets every Store app read the folder. Details in [S6, "The program folder's permissions"](spikes/S6-shell-ui.md#the-program-folders-permissions-m1-follow-up).
- **Per-site zoom at close (checked again in M4):** refuted: "a change just before closing is lost". A normal close writes it; the M1 check had ended the process by force during shutdown. Details in [S6, "M1's half-done items, checked again"](spikes/S6-shell-ui.md#m1s-half-done-items-checked-again-m4).
- **Tabs that cannot be seen (M2 follow-up):** refuted: "shown and hidden with `ShowWindow` + `BrowserHost::was_hidden`". CEF leaves `was_hidden` unimplemented for Chrome style browsers; hiding the tab's window is what hides the page. **New:** Chromium ignores a hide before a page's first show, so a tab created hidden ran at full speed until it was first shown; DevTools `Page.setWebLifecycleState` (frozen, then active) hides it directly. Details in [S6, "Tabs that cannot be seen"](spikes/S6-shell-ui.md#tabs-that-cannot-be-seen-m2-follow-up).

### D110. The site card: the lock beside the address opens it; it sums up the panes and acts through their RPCs
- The lock (`#site`, before the address field) opens the card in the sidebar, as the other panes open. A click in the address still edits the address: opening a card there would take the click away from typing.
- Its sections, in the spec's order: who you are here (the identity, the account, a persona select, Tell the truth, Burner), Shield (the counts, Pause, Fix with AI, Rebuild, Details), Data (storage size, Scrub, Sign out, Presets and rules), Fixes (each recipe for the site with an on switch, Roll back, Edit), Login (the usernames saved for the site, Sign in as, Manage). Each action is the RPC its pane already uses, and takes effect with the card still open.
- Details, Presets and rules, Edit and Manage open the full pane, or Settings at its section (`openSettings` takes a `section`, an id of letters, digits and hyphens).
- One new RPC, `siteCard`: the showing site's recipes (as Settings lists them) and saved usernames. The shell may also call `setRecipe` and `rollBackRecipe`, which do what they do for Settings. Delete stays in Settings.
- Tell the truth from the card tells the hardware, the least the identity card offers; the identity card in the persona switcher keeps the other scopes.

Not yet: cookie counts, the cache's size and the site's permissions in Data. Storage is the one size the shell already measures.

### D111. The first run: four screens on the welcome page, one at a time; the imports shared with Settings
- `renegade://welcome/` keeps its address and its "shown once" setting. Its sections (Welcome, AI, Search, Bring your stuff) show one at a time; Back, Next, "n of 4" and Skip all move between them, and the keyboard goes to each screen's heading. No new RPC: every control saves as it changes, as it did, so a skipped screen keeps its default.
- The AI screen comes before Search, as the spec orders them; the AI's own setup (`ai.js`) is unchanged.
- Bring your stuff uses the ids and RPCs of Settings' imports. Their handlers moved from `settings.js` into `import.js`, which both pages load, rather than being copied.
- The house-ad question (screen 5) is left out until O10 is answered.

### D112. Settings › About from the `get` reply; extension cards show the extension's own icon
- About is the last section: the version (`CARGO_PKG_VERSION`, added to Settings' `get` reply rather than a new RPC), the licence (AGPL-3.0-or-later, linked to its text) and the source code, linked from `CARGO_PKG_REPOSITORY`. The workspace named no repository while it was private, so the row stayed hidden until `repository` was set in the workspace's `Cargo.toml`. Under AGPL that link is how users find the source: it is set since the repository went public (D168).
- The settings host serves `/extension-icon/<id>`, the route the shell's tray already has (D123's leftover), only to the settings page itself (`from_own_page`), so no other page learns which extensions are installed. A card shows the icon of a switched-on extension, and the letter tile when it is off or has no raster icon (the image's error swaps the tile in). The install dialog keeps the tile: the extension is not installed yet.

### D113. The accessibility pass: icon buttons named by `aria-label`, one live region for what changes, focus back where it was
The shell's icon buttons kept their glyph as text (D121), but a button's name comes from its text before its `title`, so a screen reader said "📌" or "☆". Every icon button now has an `aria-label` (its tooltip); the pin, close and save buttons that showed only on hover also show while the row holds the keyboard (`:focus-within`), so Tab reaches them.

What changes is said through one polite live region, `#announce`, rather than a live region per status line: a download that finishes or fails (not each progress step), the Shield count once a page has loaded (not each request), the AI starting a job, and the address bar's chosen row. The list is a window of its own that never takes the keyboard (D16), so `aria-activedescendant` cannot reach it: the address bar is a `combobox` whose `aria-expanded` follows the list, and `listSelect` now returns the chosen row for the shell to say.

A pane opened from the keyboard in the shell gives it back to the control that opened it when it closes; opened by a click, a shortcut or from the page, the page gets it, as before. Esc on the "already open" and "save login" offers is their Not now. A Settings section picked in the navigation takes the keyboard to its heading.

Contrast: `--dim`, `--accent-mid` and `--danger` fell under 4.5:1 on hover and selected rows; they are a little lighter now (`#97979f`, `#ff6838`, `#f86b60`), and every text colour stays at 4.5:1 or more up to `--selected`. Under Windows' contrast themes (`forced-colors`) a toggle is the plain checkbox it is and the mask icons take the button text colour. Reduced motion was already handled in `base.css` for every page, the shell's `pulse` and `pane-in` included.

### D114. A light theme from the same tokens: `theme.css` served per the setting, linked by every page
The design pass made everything dark (D120) and left a light theme for later. Settings › General › Theme now offers Dark (the default and the spirit), Light and Follow system, kept as `shell.theme`.

- The light values are one file, `ui/light.css`: the token names of `base.css` with light neutrals and the darker end of the orange-to-red range, so text keeps 4.5:1 up to a selected row and white text sits on the accent and danger fills (the dark theme puts the window colour on them). `scripts/contrast.py` checks every pair for both themes; the figures are in [experience.md › Look](specs/experience.md#look).
- Renegade serves `/theme.css` on every `renegade://` host from the setting: nothing, the light file, or the light file under `prefers-color-scheme: light`. Each page links it after its own stylesheet, so no page needs script for it and rebuilt pages, which run none, get it too. Its rule is `:root:root`, so the order of stylesheets does not matter.
- Changing it runs a few lines in the shell, its list and every open `renegade://` tab that link `theme.css` again at a new address and drop the old link once the new one loaded: no reload, no flash.
- ⚠ Follow system relies on CEF passing Windows' app mode to `prefers-color-scheme`, as Chrome does; checked in a Chromium pane, not yet in the running app.

Rejected: `@import "theme.css"` at the top of `base.css` (the handoff's idea). Swapping a nested import through the CSSOM left Chromium with no stylesheets on the page, and a cache-busting address on the outer link would still leave the inner imports to the cache. Also rejected: CEF's own colour-scheme preference, which would turn every web page light or dark too, and a reload of each page on change, which would lose the shell's and Settings' state.

### D115. A hidden list keeps the vault's rows until the next rows or a pick
Owner's report: **Sign in as** filled, but a login picked in the list under a field filled nothing. Seen in a test profile with real mouse clicks: the press on the list (a `WS_EX_NOACTIVATE` window that refuses focus) still deactivates the main window, so `FocusChanged(None)` and the page's `vault.blur` hide the list, and hiding cleared the vault's rows. The list's `listPick` came about a millisecond later, found no vault rows and went to the address bar's pick, which had none. Picks sent through DevTools, which move no focus, filled every time, which is why the tests missed it.

The address bar's rows already outlived the hide for this reason; the vault's now do too: `hide_list` no longer clears them, the next rows (the address bar's, or another field's) or a pick do. Nothing is looser: the pick still fills only the tab the list was for, while it shows, after `Logins::fill` checks the page's site again, and `fill.js` checks the origin.

### D116. A stopped extension worker is started with `ServiceWorker.startWorker` before a click or a badge read

Owner's report: a store extension whose button (no popup) calls `chrome.tabs.create` did nothing. Checked in a test profile with an unpacked copy of that behaviour: with the worker stopped (`ServiceWorker.stopAllWorkers` from a tab's session), `Target.getTargets` lists no worker, D89's dispatch fails with "the extension's worker is not running" and the click is lost. With the worker running, the click opens the extension's page and D86's adopt path makes it a Renegade tab: the adopt path was not the cause.

- **The wake:** when the worker is not among the targets, `extension_worker` sends the showing tab's own session `ServiceWorker.enable`, `ServiceWorker.startWorker` with the scope `chrome-extension://<id>/`, then `ServiceWorker.disable`, and looks for the worker again: every 100 ms, 20 times at most. Without `enable`, `startWorker` answers "ServiceWorker domain not enabled". Through the tab's session the worker starts in the tab's own storage partition, so in its persona's context. In the check the worker's target was there at the first look after the start, and the click's tab opened.
- **Badges** go through the same path, so a badge read wakes a stopped worker too. That keeps workers awake a little more (a read when a tab shows or finishes loading), for badges that are right.
- A click that still reaches no worker is logged as a warning; a badge read that fails stays at debug.

⚠ Not seen: Chromium stopping the worker by itself after 30 s idle. In the test profile the worker stayed up for minutes and `Target.getTargets` showed it as attached before Renegade asked anything; something keeps a DevTools session on it (to find out in M9's end check). The fix does not depend on why it stopped.

Also seen: each click that opens a tab logs "Chrome opened a window of its own with no address; closed it", with the tab adopted all the same.

Rejected: waking by opening an extension page (a tab the user did not ask for); keeping workers alive (against MV3's design, and memory).

### D117. YouTube's "Experiencing interruptions?" toast: a cosmetic rule by its text, in the sites pack
YouTube shows the toast to people who block its ads. Its text is in none of YouTube's client scripts: the server sends it, as it sends every toast, and it did not show for a check with no ad blocking, so the answer that carries it could not be recorded. So a response prune was out; the `sites` pack's YouTube recipe (version 2) hides it with two procedural rules: the wrapper `snackbar-container > div:has(> snackbar-view-model)` YouTube makes fresh for each toast (seen live: a second toast gets a new one, and both go when the toast ends), and the older `yt-notification-action-renderer`, each only when its text has "Experiencing interruptions?". The toast holds nothing the page needs, and the hide is a ledger line like any list rule, with the Shield panel's unhide as its way back. Limit: English text only; another language is one more rule in the pack.

**Revisit if** the answer that carries the toast is recorded: pruning it there keeps it from flashing.

### D118. The user stylesheet: `<profile>/user.css`, served as `/user.css` after `theme.css`; `--safe-mode` skips it
The spec promised a user stylesheet "loaded if present" that a safe-mode start ignores.

- The file is `user.css` in the profile. Renegade serves it as `/user.css` (`text/css`) on every `renegade://` host, read from disk at each request, and every page links it after `theme.css`, rebuilt pages included. No file, an unreadable one or a safe-mode start serve an empty stylesheet, not an error.
- Only Renegade's own pages get it: the shell, or a frame whose address is `renegade://`; anything else gets 403. Web pages cannot reach the scheme at all (S6), so this is a second lock. The pages' CSP is unchanged: the CSS can use Renegade's own files and `data:` images, never a web address, a web font or script.
- Settings › General › User stylesheet: Show file makes the file (a one-line comment) if there is none and selects it in Explorer; Apply links `theme.css` and `user.css` again in every page, as a theme change does. No editor and no file watcher: the user saves, then presses Apply (or reloads the page).
- Safe mode is a command-line switch, `--safe-mode`, the simplest way back from CSS that hides the very button to undo it: no key-at-start detection. Deleting the file does the same for good. A start that hands over to a running Renegade does not change that one; close it first.

**Revisit if** users ask to style web pages too (that is a different trust boundary: a per-site stylesheet in the page agent), or a launcher-driven safe mode after crashes is built.

### D120. One set of design tokens for the whole UI: dark anthracite, an orange accent, red for danger; system fonts only
The owner's direction (2026-11-28): flat, easy to read, zero fluff, shadcn-like; orange to red on dark anthracite. Until now the shell was dark with its own colours and the pages were light with others.

- `ui/base.css` holds the tokens (colours, type, spacing, radius, motion) and the components both sides use; `shell.css`, `list.css` and `page.css` import it, and `renegade://` serves it on every host that serves those. The palette, contrast figures and rules are in [experience.md › Look](specs/experience.md#look).
- Every `button`, text field and select on a `renegade://` page takes the component look by itself; the shell's body has class `shell` and styles its own buttons, which are icons and rows more than buttons.
- Text on the orange is the window colour: white on it is under 3:1.
- Fonts: Segoe UI Variable and Cascadia Mono, which ship with Windows 11, then the system's. Bundling a font would add a file and a licence for little gain on the one platform built for.
- Dark only for now. The pages were light; they follow the shell. A light theme is the same components with other token values.

Rejected: a CSS framework (Tailwind, shadcn's own React components): a build step and a dependency for a few hundred lines of CSS (D3, rule 5).

### D121. The shell's icons are line icons drawn for Renegade, as CSS masks; a command row shows its key
The shell used text glyphs and emoji (📌, 🧩, ⚙, ⚡) that render in colour and at different weights.

- Fourteen 16 px line icons (back, forward, reload, stop, close, plus, settings, extensions, star, pin, unpin, fold, save) are SVG paths in `shell.css`, used as `mask-image` filled with `currentColor`, so they follow hover and state colours. They are `data:` URLs, which the shell's default CSP allows (`img-src 'self' data:`). Drawn here, so no icon set and no licence to carry.
- The script still writes its glyph into each icon button; the stylesheet hides it (`font-size: 0`). Screen readers keep the label, and the script changed only by a class for the two icons whose state the stylesheet cannot see (`.stop` on reload, `.folded` on a trail's caret).
- The address bar's list shows a command's key (`key` in its row: the key rebound in Settings › Shortcuts, else Chrome's) where one runs the same command: New tab and Close this tab so far.
- Pane hints moved into tooltips: the persona switcher's Shift-click line, Scrub's notes on cookies, cache and Keep nothing.

Not done: a key on the sidebar's New tab row. It would need the shell to know the rebound key; its tooltip still says Ctrl+T.

### D122. Settings: a left navigation of sections, one shown at a time, each setting a row
Settings was one long page, each setting followed by its full explanation.

- Sections in a left navigation: General, Search, Shield, Privacy and personas, History and bookmarks, Vault, Extensions, AI and Shortcuts. The address's `#hash` picks the section: a section's own id (`#s-vault`) or any element in it (`#shortcuts`, `#sites`, `#bookmarks`, `#extensions`); `#add=` and `#crx=` open Extensions. No About yet: the page has nothing to say there until an RPC gives the version.
- Each setting is a `.row`: a label, one dim sentence, the control. The rest of its explanation is behind a "Learn more" `<details>`. Where a setting sends something somewhere (suggestions, breach check, SponsorBlock, archive lookups, extension updates), the dim sentence says where, not only Learn more.
- A search field filters rows by label and hint across all sections; a section whose title matches shows whole. `/` focuses it, Esc empties it. Shortcut rows inside the table are not searched one by one.
- Markup only moved: every id, control, label meaning and RPC is as before. History sat before Vault in the document because both had an element with id `import-status`; D123 gave them their own ids.

### D123. Settings › Extensions: one Add box, the install question as a dialog, installed extensions as cards
- One Add box takes a Chrome Web Store address (Add) or a `.crx` file (its button is the file field's label). Load unpacked stays behind Developer mode.
- The install question is a native `<dialog>` opened with `showModal()`: a letter tile, the name, the version (and the one it replaces), the plain-words list the app already makes from the checked manifest (`asks`), the persona note, then Cancel and Install. Esc or Cancel closes it without installing, as Cancel did before.
- Installed extensions are cards: tile, name (id in its tooltip), version and source, "What it can do" behind a disclosure, Options, Remove, an on switch. An update that asks for more shows as a line under its card, as before.
- The tile shows the name's first letter. The extension's icon file is served only to the shell's tray, and only for a running extension; showing it here needs a route on the settings host, which is left for later.
- The vault's and the browser import's status lines got their own ids (`logins-import-status`, `browser-import-status`), so the section order no longer matters.

### D124. Renegade's mark: a one-line R breaking out of its tile; the .ico is made from the SVG by a script
- The mark is `ui/logo.svg`, drawn for Renegade (no font, no clip-art): a single 2-unit stroke on a 32-unit grid, an R whose leg runs on through the bottom-right corner of its anthracite tile (`#1a1a1d`, radius 7), orange `#ff7a1a` to red `#f4423c` along the stroke. The stem and bars sit on odd units, so at 16 px they are whole pixels. It replaces the placeholder `docs/logo.svg`; the README shows the mark from `ui/`.
- `scripts/icon.py` makes `packaging/windows/renegade.ico` (16, 24, 32, 48, 64, 128, 256 px) and `renegade.res` from it. Edge or Chrome draws the SVG headless at each size, so small sizes are drawn, not scaled down; Pillow cuts them apart. Every image in the .ico is a PNG. Both files are committed, so a build needs neither Python nor a browser; run the script again after changing the SVG.
- The executables carry it as a compiled resource the MSVC linker takes as it is (`build.rs` of `renegade-app` and `renegade-launcher`), so no `rc.exe` and no new dependency. The sandboxed form's `renegade.exe` is CEF's prebuilt bootstrap, so `scripts/build-sandboxed.ps1` writes the icon into its resources (`UpdateResource`, icon group 32512, the one CEF's uses); the bootstrap is not signed, so nothing breaks.
- The window sets its title-bar and taskbar icons from the .ico through CEF (`set_window_icon`, `set_window_app_icon`), the same in both forms. Checked on the running window: `WM_GETICON` gives the mark at 24 and 48 px at 150 % scale.
- The installer uses it (`SetupIconFile`). The `renegade://` pages name it as their favicon, the welcome page and the sidebar show it beside the name, and a `renegade://` tab's tile in the sidebar is the mark instead of a letter.

### D125. The other renegade:// pages on the tokens: welcome, new tab, the AI's setup, rebuilt pages
- **Welcome:** one centred column (600 px): the mark and title, one dim line, then Search (the engines as rows of a card) and AI, and Continue as the page's primary button at the end. The ids `choice.js` and `ai.js` use are unchanged.
- **New tab:** the mark, "New tab" and one dim line, centred.
- **The AI's setup** (`ai.js`, on the welcome page and in Settings › AI): each road is a card with a small heading. A field is a label beside its control (`p.field`, stacked on narrow windows). "Set it up" and the exit's yes are primary, "Remove Ollama" and "Forget the key" danger, "No AI" and "Turn AI off" ghost. The exit is a dashed card. Only class names and the labels' trailing colons changed; every call and step is as before.
- **Rebuilt pages** (`reforge.css`): dark on the token colours, the system sans at 17 px for reading, an orange link colour, and a quiet sticky bar. The page's CSP loads only this stylesheet, so the tokens it uses are copied into it rather than imported from `base.css`. It no longer follows a light OS theme; nothing in Renegade does yet (Look).


### D130. Authenticode: the launcher and installer signed, the pin is the key, checked in Rust
M8 slice 7. The updater must check that a program it would run carries Renegade's signature, with a self-signed certificate (D10) Windows does not trust.

- `WinVerifyTrust` cannot say "signed by this key" for an untrusted root, and needs FFI. `renegade-updater::authenticode` parses the PE file and the PKCS #7 blob itself and checks the signature with `ring`, already a dependency: about 300 lines, no new crate. Only DER, the first signature and SHA-256 (what `Set-AuthenticodeSignature` and signtool write). The pin is the certificate's key, not its chain, dates or the certificates the file carries; a timestamp is not needed.
- Only the launcher and the installer are signed. CEF's bootstrap exits at start when `renegade.exe` or `renegade.dll` carries a signature Windows does not trust (checked on a sandboxed release build: either one signed with a throwaway self-signed certificate, exit 0x80000003; unsigned, it starts). The manifest's hashes cover those files. Once the certificate is trusted, they are signed too, after `build-sandboxed.ps1` writes the icon into the bootstrap.
- Signing is PowerShell's `Set-AuthenticodeSignature`, so no Windows SDK on the build machine. `sign.ps1` refuses any certificate but the pinned one, since the updater would refuse what it signed.
- The release tool checks the installer before it writes anything: a release whose installer the app would refuse is never published. `--unsigned=yes` is for development builds.
- Tests use `tests/fixtures/updater/`: an empty program signed by a throwaway certificate whose private key was deleted, its `.cer`, and another `.cer`. No key in the repository.

### D131. Releases: `bump.ps1` tags, the Release workflow makes a draft from the tag, both workflows by hand
M8 slice 8.

- **`scripts/bump.ps1`** does the version's bookkeeping and nothing remote: both workspaces' versions (the sandboxed crate is its own workspace, D21) and lock files (`cargo update --workspace --offline`), the CHANGELOG's Unreleased entries under `## [x.y.z] - <date>`, a commit and a `vx.y.z` tag. It refuses an empty Unreleased section, so every release has notes. Pushing stays a person's step.
- **The Release workflow runs on a tag**, not on a push to `main` that changes the version as the spec first said: a tag names exactly what was built, and starting it by hand (`workflow_dispatch`, Actions minutes are scarce while private) needs a ref anyway. It refuses a ref that is not `v<the Cargo.toml version>`. The plan was to trigger it on pushed `v*` tags once public; D168 keeps it by hand, since a runner has only stock CEF.
- **The previous builds come from the published portable zips** (the last three non-draft releases): the zip is the install layout, so its `versions/<v>/` is exactly what the release tool's `--previous` wants, and nothing else has to be kept.
- **It makes a draft.** The owner reads it and publishes it. The update tree goes up as one zip, since GitHub's release assets have no folders; where it is served is still O11. (Since D169 it goes up flat, one asset per file.)
- **Keys:** the secrets are written to the runner's temporary folder only for the steps that use them and removed in an `always()` step. `sign.ps1` refuses a certificate other than the pinned one (D130).
- **CI** (`ci.yml`) was already there, by hand until public; unchanged. (Since D168 it runs on pull requests and `main`.)

Rejected: one script that bumps, builds and publishes locally (the build machine would hold the keys; a workflow keeps them in secrets); a pre-release channel now (the manifest has `channel`; nothing reads beta yet).

### D132. Settings › Updates: the engine fetches, a worker thread builds, the launcher switches
M8 slice 9.

- **Fetches through the engine** (D22: no cookies, the engine's DNS and proxy), like the packs. `Install::update` wants a blocking fetch, so the app fetches first and hands the worker the bytes; a URL the build asks for that was not fetched (a bad patch's full file) is fetched and the build run again, three rounds at most. ponytail: the fetched files are held in memory until built (the engine's DLL compressed is about 96 MB); fetch to files (`fetch_to_file`) if that hurts.
- **Hashing and building run on a thread** whose result comes back through the engine's waker: never on the UI thread.
- **Nothing is replaced while Renegade runs.** The build goes beside the version running, `current.json` points at it, and Restart now restarts through the launcher (the restart of Extensions, now started from the launcher when there is one), which starts it and falls back if it keeps failing (D72).
- **Only an installed copy updates**: the launcher sets `RENEGADE_LAUNCHER`. A build run from `target/` reports a newer release and does nothing else.
- **The source override** needs its key with it: a fork's manifests are never checked against Renegade's key, nor Renegade's against a fork's. `https`, or loopback for testing.
- **Modes:** Automatic (default), Ask first, Off. Off is §12's switch: nothing is sent. No built-in source yet (O11: while the repository was private, and since D168 because release assets have no folders), so by default nothing is sent either. (Since D169 the built-in source is the repository's GitHub releases.)
- **Settings in the store** (`updates.*`), no migration: the update state is the install's `current.json` and markers (D72); `update_state` in `renegade.db` is not needed yet.

Not yet: the beta channel (nothing publishes one), a manual roll back, running the installer.

### D135. Tabs are dragged with pointer events, and move with the tabs under them
M10, owner's request 2026-11-28 ("groupable tabs, pinning tabs, saving tab sessions"); [tabs-and-omnibox.md](specs/tabs-and-omnibox.md), Structure: trails.

- **Pointer events, not HTML drag and drop.** The shell captures the pointer once it has moved 5 px and works out the drop itself (`elementFromPoint`). HTML drag and drop would go through the operating system's drag loop, show a drag image the shell does not control, and say nothing useful about a drop outside the window; with the pointer captured, the shell still hears the release there, which is what multiple windows need (`droppedOutside` in `ui/shell.js` is the hook). Confirmed in the running app (D143): the release outside the window reaches the shell, with screen coordinates.
- **A tab moves with the tabs under it**, as a branch of the tree, so a drag never scatters a trail. The exception is the pinned row: a pinned tab has no children (M4), so a tab pinned by a drop goes alone and its children move up, as with the pin button.
- **Three zones on a sidebar row** (top quarter before, middle under, bottom quarter after), as outliners and file trees do; two on the strip and the pinned row, which show no tree.
- **Keys:** Chrome's Ctrl+Shift+PgUp and PgDn move the tab among its siblings; Alt+Shift+→ and ← indent and outdent it, the outliners' keys (Tab is the page's, and Alt+arrows are back and forward). All four are rebindable.
- **The tab's menu** is the first context menu of the shell. It shows beside the row over the sidebar; with tabs along the top it is a pane in the sidebar, because the page's own window covers everything under the strip (the strip's rule, M4).

Rejected: a drop target per trail only (moving within a trail needs rows); dragging a tab without its children (a trail would split in two with one drop); a drag image of the row (the dimmed row and the accent line say enough).

### D136. Manual tab groups: a layer above the trails, kept together in the tabs' order
M10, owner's request 2026-11-28 ("groupable tabs"); [tabs-and-omnibox.md](specs/tabs-and-omnibox.md), Structure: trails.

- **A group is not a trail.** A trail is where tabs came from (the tree); a group is what the user put together. Each tab carries a group id; the groups (name, colour) live beside the tabs. A tab keeps its parent inside the group; one whose parent stays outside becomes a root there, so the sidebar's order stays the tree's.
- **A group's tabs follow one another** in the tabs' list, as Chrome's do. One rule, applied after every change (`tidy_groups`), keeps that true instead of a check in each place that changes the tree: pinned tabs are in no group; a tab opened from a grouped tab, landing right after the group, joins it; a tab cut off from its group's first run leaves it; an empty group is gone. A moved tab takes the group of the tab it is dropped at (D135's moves), so a drop decides membership without a separate gesture.
- **Selection lives in the shell** (Ctrl+click, Shift+click), not the app: only the tab menu uses it, and it sends the ids.
- **Colours are names** (`orange`, `coral`, `red`, `grey`, `light`), styled from the design tokens (accent, accent-mid, danger, control, muted), so a theme restyles them and the store keeps no colour values.
- **Saved on the tab rows** (group id, name, colour; migration `0021_tab_group.sql`) rather than in a table of their own: a group exists only through its tabs, and the session is written whole each time. Burner tabs are skipped as before.
- **Triage makes groups.** Its place and topic proposals used to move the tabs under the first one's trail and name it; that mixed "where from" with "what about". They now make a group named after the place or topic, and look at groups as well as trails when deciding whether tabs are spread.

Rejected: groups as named trails under a stand-in tab (a fake tab in the list); folds saved (trails' are not either); a colour picker (five token colours read on the anthracite and keep the shell flat).

### D137. A selection, a group or a window saved as a session: one save, two closing rules
M10, owner's request 2026-11-28 ("saving tab sessions"); [tabs-and-omnibox.md](specs/tabs-and-omnibox.md), Sessions.

- **One save for every set of tabs.** The trail's ⤓, a selection, a group and the window all go through `save_tabs(indices, name, close)`; only who picks the tabs and the name differ (the trail's or first tab's trail name, the group's name, "All tabs · N").
- **A selection or a group closes; the window stays open.** Picking tabs to save is putting them away, as the trail's "Save and close" already was; saving the whole window is a snapshot, and closing every tab would leave an empty window.
- **Groups and trail names are kept** on the session's tab rows (migration 0022), as D136 keeps them on the window's: a group exists only through its tabs. Resumed, each saved group becomes a new group, so a session resumed twice is two groups, not one merged with tabs already open.
- **Pinned tabs come back unpinned.** The window's save includes them, but a resumed session opens beside the tabs already there, and a second copy of a pinned tab in the pinned row would be clutter; no `pinned` column.
- **Burners' tabs are never saved**, as before: left out of every save and left open.

Rejected: a session list per window (D140 shares saved sessions between windows); merging a resumed group into an open group of the same name (names are not identities); a dialog to name the session before saving (the name comes from the tabs; renaming sessions can come when asked for).

### D140. Several windows in one process; a tab moves between them by reparenting its native window
M10, the owner's request of 2026-11-28 (spike [S9](spikes/S9-windows.md)). Every window is a Views top-level with its own Alloy shell view on the shell's context, and is named by its shell's `ViewId`. A tab is a native child of exactly one window at a time (D16). "Move tab to window" reparents the tab's window (`SetParent`), places it at the new window's client DIP × that window's scale, raises it above the shell and focuses it if it shows: the page does not reload and keeps its state, persona and history. Chrome's own UI around a tab (dialogs, "Leave site?", find bar, the full-screen bubble) follows it by itself.

- **Per window:** its tabs, trails, pinned tabs, showing tab (and split pair), the shell's state, full screen, focus bookkeeping, its bounds. **Shared:** personas and their jars, Shield, the shelf, saved sessions, history, settings, downloads, the profile.
- **Closing a window** that is not the last closes its tabs to the shelf, as closing a tab does. Closing the last one quits, and the session keeps every window as it is today for one.
- **The session** saves every window with its bounds and its tabs; burner tabs are never saved, in any window.
- **No burner window.** Ctrl+N opens a window; Ctrl+Shift+N stays the burner tab. A burner is a persona of a tab, so a burner tab can be moved to any window and stays a burner; a window kind of its own would add nothing a tab does not already have.
- **Our owned windows** (the address bar's list, the persona switcher, extension popups) belong to the window that opens them; their owner is fixed when made, so they are made per window rather than moved (S9 ⚠).

Rejected: closing the tab and opening its address again in the other window (a reload: loses the page's state, form input and back list); one top-level window per tab (S6: not a browser window anyone wants); a separate process per window (personas, Shield and the profile would have to be shared across processes).

**Revisit if** a CEF update stops a reparented Chrome style browser from drawing, taking focus or keeping its dialogs with it (S9 is the check), or with macOS and Linux (M11), where the child window is not a Win32 window.

### D141. The app handles one window at a time: the others' parts trade places with it
M10, multiple windows (D140, slice 2). The browser's state was written for one window: `tabs`, `active`, the split, the peek, the address bar's list and full screen are fields used in hundreds of places. Each window's part (`Win` in `crates/renegade-app/src/browser/windows.rs`) is kept in those same fields while that window is handled; the other windows' parts wait beside them. A key, a shell's request or an engine event is handled in the window of its view (`visit`), and the window the user is in comes back afterwards (`go_home`). What comes from no window (a tab an extension opened, a fetch) goes to the window the user is in, which the engine reports on activation (`FocusChanged`). Anything shared looks through every window: finding a tab by view, a burner's last tab, a site's last tab for Scrub on close. Each window's shell gets its own state, pushed to all of them after every change, with the other windows' showing titles for "Move tab to window".

- Moving a tab: it leaves its trail (its children move up, as when it closes), goes to the end of the other window (or of its pinned row), shows there and that window comes to the front. A window left with no tab closes.
- Ctrl+N opens a window 32 DIP below and right of the one it came from, maximized if that one is, with a new tab of the showing tab's persona. It is rebindable.
- The session is one `Session` a window (migration `0023_windows.sql`: the window table one row per window, and each tab's window); a window with nothing to save (only burner tabs) is not saved, unless none has anything.

Rejected: rewriting the state as a list of windows with every method taking one (thousands of lines of churn and conflicts with every other running change, for the same behaviour); one `State` per window (personas, Shield, the shelf and the history are shared, and the engine delegate is one).

**Revisit if** a feature needs two windows at once in one step beyond a move (a drag between windows, slice 3, is a move).

### D142. The engine keeps a list of windows; a window in the background is never activated by a focus
M10, multiple windows (D140, slice 2). `renegade-engine-cef`'s state holds a `Vec` of windows (shell, Views window, focus bookkeeping, hidden, list); each tab names its window. The engine API names a window by its shell's view: `ViewOptions::window`, `move_view`, `activate_window`, and the window in `set_window_shown`, `set_fullscreen`, `create_popup`, `open_extension_popup`, `PageRequest::window`, `WindowChanged` and `WindowClosed`.

- **Focus.** `Engine::focus` on a view in a window that is not active only remembers it for when that window is active again: Win32 `SetFocus` would activate the window, and the app handles events of background windows (a tab closing there shows its neighbour). `activate_window` brings a window to the front.
- **Closing.** Tabs close `with_window` only when the last window closes or Renegade quits (`close_window`, which now closes every window). Closing another window closes its tabs as if by hand, so the app shelves them. A window closes with its last tab, whether it closed or moved away.
- **Order.** A tab whose jar is ready before its new window exists (Ctrl+N), or a tab moved into a window being made, is made or moved there once the window exists (`on_window_created`).

**Revisit if** Views ever activates a window on `request_focus`, or a window should stay open with no tab.

### D143. A tab dragged out lands in the window under the pointer, found by Win32; or a new window there
M10, multiple windows (D140, slice 3); [tabs-and-omnibox.md](specs/tabs-and-omnibox.md), Windows. Checked first in the running app (S9, "Found in slice 3"): with the pointer captured (D135), the release outside the shell's window reaches the shell as `pointerup`, its client coordinates outside the viewport and `screenX`/`screenY` in DIP; a real mouse drag (Win32 `SetCursorPos` and `mouse_event`) moved one tab to a new window and another onto the second window.

- **The shell says where; the app decides what.** The shell sends `dropOutside { id, x, y }` (screen DIP). The app asks the engine which of its windows is on top at that point (`Engine::window_at`): another window → `move_to_window` there; none → a new window there, the size of the one the tab left, not maximized; its own window (its edge) → nothing.
- **Win32 finds the window, not our bounds.** `window_at` converts the point to pixels (`display_convert_screen_point_to_pixels`), takes `WindowFromPoint`'s top-level ancestor and compares it with our Views windows' handles. Bounds the app keeps cannot say which window is on top, or whether another program covers ours there.
- **The whole window is the target**, not only its sidebar: the tab goes to the end of its tabs, as "Move tab to window" does. A place among them would need the other shell's rows under a screen point, a second round trip for a small gain.
- **Views keeps a new window on the screen**: one asked for partly off the display is moved onto it (seen: a window asked for past the right edge opened flush with it).

Rejected: HTML drag and drop across windows (D135: the OS drag loop and its image, and no drop event outside our windows); hit-testing the app's saved window bounds (no z-order, ignores other programs' windows).

**Revisit if** a drop needs a place among the other window's tabs, or with macOS and Linux (M11), where `WindowFromPoint` does not exist.

### D144. The page gist: the agent's main text at its health report, asked for by the app; only the vector kept

M6. The spec's text gist of each visited page (tabs-and-omnibox, Semantic recall) comes from the page agent, which already looks at a settled page for the verifier. When the app asks (its answer to the main frame's `start` carries `gist: true`), the agent's first health report also carries the drawn text (`innerText`) of the page's `article` or `main` element, else the body, whitespace made single spaces, cut at 1,000 characters; `renegade_shield::agent` bounds it again (single spaces, no control characters, `GIST_MAX` characters, read no further). The app embeds a page the history keeps as its title, address and gist, 32 a job, background, once a page a run, in place of the vector of title and address alone (`Ai::gist`).

- **Asked only when it can be used:** AI on with an `embed` model; a local model, or a cloud provider with the consents for parts of pages and for history (the job's kind is `PageSnapshots`, which the queue checks too). Otherwise the agent reads nothing and the page's text never reaches the browser process for this.
- **Never a burner's:** a burner's tab is not asked, and a gist from one is dropped (the history keeps none of its pages either).
- **Forgetting:** the text is not stored, only the vector in `embedding`, so the history's Forget and Expire take it as before (D82); a page forgotten before its vector came is not kept. No migration.
- **Title-only vectors stay** for pages not visited since; a gisted page is left out of the title-only batches, and one such batch under way does not overwrite its vector.

Rejected: Reforge's extractor or Forge's outline (`page_source` serialised and cut in Rust: a DOM round trip per page for what the agent sees anyway); storing the gist's text (a column to keep in step with the history, for nothing recall needs); a version on the model column to make every vector again (pages are gisted as they are revisited).

**Revisit if** recall should know gisted from title-only vectors after a restart (a page is gisted again each run it is visited), or readability-grade extraction proves worth a library.

### D145. Withdrawn

Withdrawn.

### D146. The top bar's panes are popups in one keyboard-taking window over the tab
M10, the owner's request after the design pass ("the left bottom part is not a very good experience… better that they have their small popups under their buttons"); [experience.md](specs/experience.md), Popups. The Shield panel, the report form, the persona switcher, the site card and Scrub's options opened at the bottom of the sidebar, far from the button that opened them.

- **A window over the tab, like the address bar's list.** The page is a native child window over the shell (D16), so a popup must be a window of its own. `Engine::create_panel` makes it as `create_popup` makes the list (an owned frameless Alloy window on the shell's context, serving the shell's pages, S6 "Found in M4") with two differences: no `WS_EX_NOACTIVATE` and no focus handler refusing focus, so it takes the keyboard; shown with `set_visible`, it is activated and its page focused, and hidden, Renegade's window is activated again, where the engine gives focus back to what had it (`focus_on_return`). Each window has its own (the engine's `Win::popups`, the app's per-window `panel`, D141).
- **One page for every pane.** `ui/panel.html` holds the five panes and `panel.js` their code, moved out of `shell.js`; the app sends it the shell's state with every change (`dispatch`), and says which pane to show. A window per pane would mean five pages and five loads; one page loads once per window and switches panes at once.
- **The page measures, the app places.** The page says its pane's size (`panelSize`, on each pane and on every resize); the app places the window under the button's rectangle, which the shell sends with the click, kept inside the window (`Panel::rect`). The window shows only once measured, so it never flashes at the wrong size.
- **A click elsewhere is the page's `blur`.** Whatever takes the keyboard (the page, the shell, another program) blurs the popup's page, which asks to close. That click may be on the popup's own button, which then asks to open it again: the app leaves a pane closed when its button asks within 400 ms of a blur close (`TOGGLE`), so the button toggles.

Rejected: shrinking the page's window while a pane shows (the page reflows on every open); a pane per window (five loads, and the one-at-a-time rule spread over windows); closing on Renegade's window activation in the engine, as the extension popup does (it misses a click on another program, and the page's blur covers both).

**Revisit if** a popup must not take the keyboard (the offers in the sidebar), or with macOS and Linux (M11).

### D147. A restored tab's scroll position: the agent's last report, kept with the tab, sent back once in the answer to `start`

M4, the shelf's part two (D51); [tabs-and-omnibox.md](specs/tabs-and-omnibox.md), Closing is never losing. The page agent (spike S4) already runs in every web page's top frame and talks to the app, so it carries the scroll position both ways.

- **Kept, never asked for.** The agent's top frame sends `{t: "scroll", x, y}` a second after scrolling stops; the app keeps the last value on the tab, and a new address resets it. Closing, shelving and saving read that value: no round trip into a page that may be closing. The window's session is saved again on each report (the store's writer already debounces).
- **Stored with the item.** `scroll_x` and `scroll_y` on the shelf, the window's tabs and saved sessions' tabs (migration `0024_scroll.sql`), 0 by default.
- **Sent back once, in the answer to `start`.** A restored tab holds the place and the address it was at; the first `start` from its top frame takes it, and adds it to the answer only at that address (a redirect elsewhere drops it). The agent scrolls once the document has loaded, unless the address has a fragment (the page goes to its own place; the app skips those too) or the page is already off the top (the user or the page scrolled first). No new message type for the way back, and no timing guess in the app.
- **Never for burners, never for frames.** A burner's tabs are not shelved or saved, and its reports are dropped; only the top frame reports or restores.

Rejected: reading the position with a script at close (a round trip of 50 to 500 ms into a page being closed, S4); Chromium's own scroll restoration (it lives in the navigation entries a new tab cannot be given, D51); restoring frames' and elements' scroll (rare, and a cross-origin frame is not ours to read).

**Revisit if** pages that build their content after load (infinite feeds) come back short of their place often: retry the scroll when the page grows, for a few seconds.

### D148. Upkeep's schedule: off by default; once a day a site, while the user is away; the site's latest page in a hidden view, in its own persona

M6, the owner's "build what's left" (2026-11-28), on D98, which had rejected the schedule and the hidden view as new traffic. Built **off by default**: Settings › AI › **Check site fixes while you're away** (`ai.config.upkeep`), shown with AI on, and the ARCHITECTURE §12 row "Upkeep's checks". On, the app wakes every minute (a thread calling the engine's waker) and, when the user has made no input for 5 minutes and Windows does not say the computer is on battery (`GetLastInputInfo`, `GetSystemPowerStatus`), takes the site with an AI fix (`Recipes::upkept`: a forge recipe in use and on) checked longest ago, once that check is a day old. Its **hidden view** is a tab in no window's list, history or session (`State::check`): made like a background tab (`visible: false`, the engine keeps a hidden tab from taking focus, S6), muted at each page start (`PageCommand::Mute`), loading the site's latest page from the history (`History::latest_page`) in the persona of the site's latest visit (a burner's visits are never kept, so never a burner; with none, the site's home page in the first persona). The page agent and the verifier judge it as any page (D98: three misses in a row drift the fix), and a drifted fix is written again by D105's rules (its switch, a local model or the page-snapshot consent, background priority and the spending cap). The view goes once the verifier has looked, or once Forge has read its page, or after 2 minutes; one at a time. The report is Settings › Shield › Site fixes, with each AI fix's last check (`upkeep.checked`, a setting: site to time).

- **A visit is a check:** a page of the site the user loads is judged the same way, so it counts as the day's check (kept at most once an hour). The schedule loads only sites the user has not visited that day.
- **The site's own persona, not a burner:** a burner sees a signed-out page, which may differ from the user's; the spec's burner was for privacy, and the persona the user visits the site in already has that site's cookies.
- **Attempted counts as checked:** a check that timed out is not retried until the next day, so a site that never settles costs one load a day.
- **A background Forge run outlives its tab:** its trial is the site's next page (D105), so it no longer ends when its tab closes; that is what lets the hidden view close after its page is read.
- **Reforge keeps the showing tab:** Rebuild reads the page the user is on (D96), and a link out of a rebuilt page is a navigation of the tab itself before the app hears of it (D97); a hidden view would load each page twice. The hidden view is Upkeep's only.

⚠ Not checked in the running app: that a hidden view's page settles for the agent's health report before the timeout (Chromium may freeze a hidden tab once loaded, D42; frozen tabs wake 5 s a minute), and that it stays silent and never takes focus.

Rejected: the spec's schedule choices (daily, weekly, monthly, custom; "only when idle", "only on mains power" as switches) and refreshing lists and packs in a run (their own schedules already exist): one switch until someone asks for more; an offscreen (windowless) browser (a second rendering path in the engine for one feature); checking every site in one run (a burst of loads; one a minute while away is enough).

**Revisit if** the agent does not settle in a hidden view (then an unfrozen view, `set_keep_running` for its site), users want the choices back, or Chromium's freezing makes checks time out.

### D149. Our own CEF: built with the proprietary codecs, from the commit the `cef` crate is generated for
M12, the owner's decision of 2026-11-28: Renegade's own CEF build turns on the proprietary codecs (`proprietary_codecs=true ffmpeg_branding=Chrome`), and the owner takes the licensing call for H.264, HEVC and AAC. It closes the codec question D36 left open. [engine-build.md](specs/engine-build.md) has the build.

- **The same CEF as the crate.** `scripts/build-engine.ps1` builds CEF 156.0.31 at commit `e603d97` (branch 8078, Chromium 156.0.8078.100) with CEF's own `automate-git.py`: the `cef` crate's bindings are generated for that commit, so another would not match them. It refuses to run when `Cargo.lock` names another CEF.
- **A drop-in for the download.** The result is laid out as the crate's own download (`<dir>\cef\156.0.31\cef_windows_x86_64\` with its `archive.json`), so `CEF_PATH` switches the app between stock CEF and ours with no code change.
- **Outside the repository, with the disk it needs.** It builds into a directory given on the command line, never inside the checkout, on any drive, and refuses to start with less than 60 GB free there. It is the leanest form: no Chromium history, Chromium's "small" checkout, release only, `symbol_level=0`, only `cefsimple`; download caches go after the checkout, and the checkout, its build and depot_tools after the distribution (`-Keep` keeps them). Peak about 45 GB, 0.4 GB kept, measured on the first run (the published figures are CEF's 200 GB with history and a debug build, Chromium's 100 GB).
- **Defines kept to the decision.** `is_official_build=true` (CEF's release builds), `symbol_level=0 blink_symbol_level=0` (no debug symbols), the codecs, `enable_widevine=true` (D36's Widevine through the component updater), `use_official_google_api_keys=false` (D20). Google's traffic stays off at run time as D20 does it, until M12's endpoint task removes it from the build.

Found while writing it: with `ffmpeg_branding=Chrome`, FFmpeg's own H.264 and AAC decoders are in the build as the software path, so D36's "no patented decoder of its own" does not hold as written (⚠ read in Chromium's FFmpeg configuration; the first build confirms it). Copyright adds nothing (stock CEF already carries FFmpeg under the LGPL, in its `CREDITS.html`); patents are the owner's call, and the legal review's before a public release.

First run on 2026-11-29: built in about 8 hours on 16 cores; `renegade-app` links against it, and a page in Renegade reports H.264 (baseline and high), AAC and HEVC as playable, through `canPlayType` and `MediaSource.isTypeSupported`, with VP9, AV1 and Opus unchanged. On the way: the Windows SDK 10.0.28000 needs its Debugging Tools ticked (any SDK's `dbghelp.dll` will do: `vs_toolchain.py` only copies it), `.PY` first in `PATHEXT` sends `gclient` to an editor, and MIDL's output from SDK .1839 differs from Chromium's checked-in copies for two type libraries (rebaseline with the command the failure prints). The script now checks the first two before downloading anything; the spec has them all.

Rejected: `ffmpeg_branding=Chromium` with Windows' decoders only (no software path: H.264 and AAC without a hardware decoder would not play, ⚠ unbuilt); a CEF newer than the crate's (the bindings would not match); building in CI now (GitHub's hosted Windows runners lack the disk).

**Revisit if** the `cef` crate moves to a new CEF (the script's four pins and a new build), or the legal review says the software decoders must go.
### D150. CRLSets: the `crlset` pack written where Chromium's component reads it; components register again

M12, after spike [S10](spikes/S10-crlset.md). Chromium loads a CRLSet only through its CRLSet component, which reads the highest version under `<user data>/CertificateRevocation/<version>/` when it registers, and `--disable-component-update` (D20) skipped that registration. So that switch goes; `--component-updater=url-source=http://127.0.0.1:9/` stays, and every component's update check still goes to a closed port on this machine (the idle capture shows nothing new). The `crlset` pack carries Google's CRLSet, base64 (packs are text). At each start, before the engine starts, the app writes it to `<profile>/engine/CertificateRevocation/<sequence>/` with a `manifest.json` naming that version, unless it is there already; Chromium takes it, deletes older versions, and refuses what it lists with `ERR_CERT_REVOKED`, a page with no way past. A maintainer fetches the CRLSet from Chromium's component update service (`scripts/crlset.py`) for the seed copy and the packs repository; the app never asks Google for it.

- **Stock CEF is enough.** No CEF API or switch takes a CRLSet; the component's folder is the way in, and needs no engine patch.
- **The seed copy ages.** Google's CRLSets say they expire within days, but an expired one still revokes everything it lists (S10); it only stops vouching that a certificate is good. The seed copy is refreshed before each release; fresher ones need the packs repository's source (D39).
- **The first page of a start can beat it.** The CRLSet is applied a moment after start; a page opened by the start itself may load before, and is checked on its next load.

Rejected: keeping `--disable-component-update` (nothing on disk is read; a patched engine would be needed); fetching from Google in the app (a new connection, rule 10); checking the CRX's signature in the script (HTTPS to Google is the trust there, and the pack's signature from then on; the script's comment names the upgrade).

**Revisit if** an idle capture shows a component's own traffic, a CEF update changes how components register, or M12's own build can take the CRLSet some other way.

### D151. Android's engine is GeckoView; the feature crates reach Kotlin through UniFFI
M13, closes O4; the owner's "Start Android now" of 2026-11-28. Comparison and sources: [S11](spikes/S11-android-engine.md).

- **GeckoView, not System WebView nor our own Chromium.** Shield needs four powers: blocking with stand-ins, rewriting requests, filtering response bodies, and scripts before the page's. A built-in (bundled, unsigned) WebExtension in GeckoView has all four: blocking `webRequest` with `redirectUrl`, `onBeforeSendHeaders` and `filterResponseData`, and main-world `document_start` content scripts in every frame. WebView has only the first and the last. It cannot redirect a subresource, change its headers or filter its body, and a refetch by the app has no request body. So YouTube's player answer, a POST, and the page's inline `ytInitialData` would keep their ads. Our own Chromium (CEF does not exist on Android, WebLayer was removed) means a Chrome fork: a Linux host with 100 GB of disk, and every Chrome security release rebased by us.
- **Personas are GeckoView `contextId`s.** One per persona, the persona's id (`persona_storage_name`), so a tab's session joins its persona's jar. The docs promise cookies and localStorage per context; IndexedDB, the cache, service workers and HSTS are ⚠ until a device shows them apart (S11).
- **Costs accepted.**
  - No WebGPU on Android until Gecko ships it (Mozilla bug 2077114). The engine lacks it; Renegade's features take nothing away, so rule 8 holds for what the engine has.
  - About 94 MB of engine for arm64; the app is split per ABI.
  - Gecko's security releases shipped by us.
  - Extensions from addons.mozilla.org, not the Chrome Web Store.
  - GeckoView is MPL-2.0, which names AGPL-3.0-or-later as a Secondary License: it combines, as `adblock` does (D4, D24).
- **The FFI layer is `crates/renegade-ffi`, through UniFFI** (`=0.33.0`, MPL-2.0). It generates Kotlin now and Swift for iOS later from one Rust interface (proc-macros). Firefox's own Android and iOS apps use it for their Rust components on the same GeckoView stack. The only `unsafe` is what its macros emit; the crate itself is `#![deny(unsafe_code)]` (rule 3). The generator is a bin behind the crate's `bindgen` feature, so normal builds do not pay for clap and askama. The `cdylib` builds and tests on the host; no Android SDK is needed until the app's own task.
- **A small first surface.** It has what the Android app's first slice calls:
  - Shield's verdicts over the default lists, with stand-ins and pauses;
  - packs verified against the pack key, installed and rolled back;
  - new personas and their storage names;
  - the vault's open, unlock, lock and lookup, with the Android keystore as a Kotlin callback (`Keystore`);
  - the address bar's history and list, kept in the app's own `renegade.db`.

  Body filtering, cosmetic rules, scriptlets, identity scripts and the vault's saving come as the app reaches them. Shield's verdict drops the desktop's `filter_body` and `measure` until then.

Rejected:
- System WebView (above).
- Our own Chromium (above). It can be weighed again once M12 shows whether we can carry Chromium builds.
- Hand-written JNI with the `jni` crate: our own `unsafe` glue and Kotlin wrappers, and nothing for Swift.

**Revisit if** a device shows `contextId` does not separate storage, the extension round trip per request is too slow for Shield (first fallback: the filter engine inside the extension as WebAssembly), or Mozilla stops publishing GeckoView.

### D152. Nudges only, no house ad; the nudge card is a centred pane of the popup window

The owner, 2026-11-28, on O10: **nudges only, no house ad.** Renegade shows no ad of any kind, its own included; D14 is superseded, and the first run keeps its four screens (D111). The house-ad parts of nudges.md, the ROADMAP task and the README line are gone. D32's reasoning holds more simply: nothing in Renegade is paid placement.

The nudge card (M10, [nudges.md](specs/nudges.md)):
- It is a pane of the shell's popup window (D146), centred near the top of the page rather than under a button, so it reuses that window's sizing, keyboard and closing rules. A click on the page closes it, as Continue.
- No dimming of the page: the popup window is opaque and as big as the card, and a second, page-sized window only to dim would cost a window per browser window for a card shown a few times a run.
- It asks when a tab's main-frame address changes while it shows, and when a tab shows: so a background tab waits until it is viewed, and frames and sub-resources never ask. ARCHITECTURE's "nudge check" at the navigation station is that, not a request handler.
- The pack's entries name product pages only, with `*` in paths for locales, and the longest matching path wins; no host-wide entry, so a company's other pages never ask. Each entry is checked as input (an `https` alternative, bare hosts, a unique id), and a pack that fails is rolled back.
- "Once a session" is once a run; "Don't ask again" and Settings' per-product boxes are one list (`nudges.silenced`). Settings, not a migration: two keys in the settings table.

Rejected: drawing the card in the page (a script in someone else's page for our own UI, and the page could see it); a host-wide `adobe.com` entry (asks on support and account pages); a `renegade://nudge` page in the tab (the site would not load underneath, and Back would land on our page).

### D153. iOS: WKWebView with content rule lists and a built-in web extension, iOS 18.4 and later
M13, "iOS after Android"; a desk study without a Mac. Comparison and sources: [S12](spikes/S12-ios-engine.md).

- **WKWebView.** App Review Guideline 2.5.6 requires WebKit everywhere but the EU and Japan, where an entitlement allows another engine. That route costs a second, region-only app and a Gecko or Blink port we would answer for to Apple's security terms (fixes within about 30 days, 90% of Web Platform Tests). Nobody has shipped one. Rejected.
- **Shield on iOS is three mechanisms, all fed by the same crates:**
  - content rule lists (`WKContentRuleList`) for blocking, plain cosmetic hiding and `block-cookies`;
  - a built-in web extension (`WKWebExtensionController`, iOS 18.4) whose `declarativeNetRequest` gives stand-ins, tracking-parameter removal and the referrer;
  - document-start user scripts in the page's world for scriptlets, identity and the page agent.
- **No response body filtering on iOS.** WKWebView cannot intercept http(s), and there is no `filterResponseData`. YouTube's JSON is pruned in the page by scriptlets instead, as uBlock Origin Lite does. Whether that is enough is ⚠ on a device.
- **The converter is `adblock`'s own** `content-blocking` feature (Brave's, for its iOS app; no new dependency), behind `Lists::content_rules` and `renegade-ffi`'s `content_rule_lists`. It reads the same lists, with the wall loaders left out, splits into lists of at most 150,000 rules, and copies every exception into each list. It also fixes `adblock` 0.13.6's literal `\^` for a separator inside a pattern. It runs on the phone after the lists download, not at pack time: the lists are not in packs on any platform, and republishing them daily would add a hosting duty for nothing. Rules that name only `$ping`, `$websocket` or `$other` are dropped by `adblock`'s converter; that is a known gap.
- **Personas are `WKWebsiteDataStore(forIdentifier:)`** (iOS 17). The UUID is derived from the persona id (`persona_data_store_id`, a version 8 UUID from SHA-256), so nothing more is stored. Burners use `nonPersistent()`.
- **The vault** keeps its secret in the Keychain behind `.biometryCurrentSet`, through the same `Keystore` callback as Android.
- **Rules 8 and 10.** The system's WebKit has WebGL 2, WASM, WebRTC, and WebGPU from iOS 26 (⚠ in WKWebView). Renegade turns off `isFraudulentWebsiteWarningEnabled`, which is on by default.
- **Swift bindings** come from the same UniFFI generator (`--language swift`); they generate on Windows. On a Mac, the app builds a static library for `aarch64-apple-ios`.
- **iOS 18.4 is the floor**, for the web extension. iOS 17 would give personas but not stand-ins or parameter removal.

Rejected:
- An alternative engine in the EU (above).
- Converting at pack time (above).
- A Safari content blocker app extension: it applies only to Safari, not our tabs.
- Our own converter: `adblock` has one.

**Revisit if** a device shows the extension's `declarativeNetRequest` does not work in an app's WKWebView (then content rules alone, and stand-ins become blocks), or Mozilla or Google ship an embeddable engine for iOS.

### D154. Android: a tab's persona is its session's `contextId`; the vault opens only after the device unlocks
M13, the Android app's second slice ([android.md](specs/android.md)).

- **Personas.** Every tab is a `GeckoSession` whose `contextId` is its persona's id (`persona_storage_name`). Moving a tab makes a new session in the other jar at the same address, as the desktop does with a new view. Seen on the emulator: cookies, localStorage and IndexedDB stay apart (S11). The kept personas are `<files>/personas.json`, app-private, not the desktop's `persona` table: nothing else on Android reads the store yet.
- **Burners are private sessions** with a `contextId` of their own: Gecko keeps their data in memory, so two burners do not share a jar and nothing reaches the disk. The built-in extension is allowed in private browsing (`setAllowedInPrivateBrowsing`), so Shield and the vault work there; a burner's visits are not recorded and its persona is never written.
- **The vault's keystore (D60) is an AES-GCM key in the Android Keystore** that needs the user's authentication (a strong biometric or the device's PIN, pattern or password) and works for 30 seconds after it. It encrypts the vault's 32-byte secret, kept app-private next to `vault.db`. The vault is opened only after the user unlocks, and closed when the app goes to the background; Android has no master password. Removing the screen lock invalidates the key: the vault file is kept, never replaced, but it does not open again.
- **The page side is the desktop's own `agent.js` and `fill.js`,** bundled into the built-in extension at build time and run as a content script in the extension's world, which the page's scripts cannot reach (on the desktop they share the page's world). What they say is still page content: Rust's `hear_vault` bounds it, the site is the one Gecko reports for the frame, and only top frames count. A login field that takes the keyboard asks the app, which answers only once the user taps a login in a bar under the page.
- `allowBackup` is off: the personas' cookies and the vault stay on the device.

Rejected:
- A key bound to each use (a `CryptoObject` per unlock): Android 11's device-credential prompt and the older confirm-credential screen do not both give one, and the window is only long enough to open the vault.
- Filling from a native dialog over the page: the bar under the page keeps the keyboard and the page in view.

**Revisit if** the keystore key's window proves too short on slow devices, or Android needs a master password (the FFI has `unlock`).

### D155. Engine patches go through CEF's own `patch.cfg`; patch iterations rebuild on a kept checkout
M12, the groundwork for the build-time patches ([engine-build.md](specs/engine-build.md), "Our patches").

- **CEF's mechanism, not ours.** Each `patches/engine/<name>.patch` (a `git diff --no-prefix` from `chromium\src`, as CEF's own) is copied into the checkout's `cef\patch\patches\` as `renegade-<name>.patch`, with an entry appended to `cef\patch\patch.cfg` as `patches += [...]`, so CEF's `patcher.py` applies ours after its own, at the same point in the build. Nothing of CEF's tooling is forked or edited.
- **Every run starts from a clean `patch.cfg`** (copied from the CEF clone in `<dir>\code\cef`), and on a kept checkout the files our previous copies touched are reverted first (CEF's `patch_updater.py --revert`). An edited or deleted patch therefore needs no new checkout.
- **Iterations run on a kept checkout** (`-Keep`, about 42 GB left on the drive) instead of the 8-hour fresh build: ninja recompiles only what a patch reaches; a rerun with no change takes about 16 minutes.
- **The MIDL rebaseline is automatic,** as it came back on the second fresh checkout: the script takes the `copy /y` line Chromium prints and builds again.
- **`-Jobs <n>`** caps siso's local jobs (added to `automate-git.py`'s `autoninja` command, which has no other way in) and runs the build at below-normal priority, after the machine crashed hard with all 16 cores compiling.
- **Each patch proves itself on the built engine** with `tests\platform\engine-check.ps1` (DevTools `Runtime.evaluate` rows; the codecs first) and the idle capture.

Rejected:
- Applying patches ourselves with `git apply` after the checkout: CEF's `patcher.py` already does it at the right moment, reports failures and knows CEF's patches touch some of the same files.
- A Chromium fork with our commits: a rebase per CEF bump, where a patch file is re-saved with `patch_updater.py --resave`.

**Revisit if** a patch must change CEF itself (`cef/` rather than Chromium): `patch.cfg` entries take a `'path'` for that, untested so far.

### D161. The identity editor's fields one line each, a bundled symbol picker, imported sessions kept once
The owner, in daily use: the identity editor's boxes were "unnecessarily large" and it needed an emoji picker; the home page's Restore card listed "Tabs from Google Chrome (…)" three and four times, and "1 tabs".

- **The large boxes were a CSS rule, not a design:** `.settings .fields input:not([type]) { flex: 1 1 220px }`, meant for a search field in a row of fields, reached inputs inside a column-direction `label`, where the flex basis is a height. The rule now takes only a `.fields` field's direct inputs; the editor's fields sit in a grid of one-line inputs (`.identity`).
- **The symbol picker is a curated grid that ships with the app** (`ui/pages/symbols.json`, about 180 emoji and symbols in six sets), the symbols picked lately (this page's `localStorage`, best effort) and those in use first, in a native `popover`; arrow keys move in the grid. Any other emoji comes from Windows' own panel (Win + .), which the page names. Lighter than a full emoji list with names (about 200 KB for the names alone, for a search Win + . already does). No network. A test checks each bundled symbol passes `valid_symbol`. No letters: D158 refuses them, since a tab without an icon already shows its site's first letter.
- **An import run again does not keep a window twice:** a window whose session would have the same name and the same tabs (address and persona, in order) as a kept one is skipped. A window whose tabs changed is a new session: it holds something the earlier one does not.
- **The copies already made go at start:** a `Tabs from …` session that repeats an earlier one exactly is deleted, the earliest kept. Only exact copies, so nothing the user could miss goes. Any session can also be deleted from the home page (its ×), as from the sidebar.
- The home page's Identities card shows each persona's symbol in place of its colour dot.

Rejected:
- Replacing the earlier import of the same browser: it would delete a session whose tabs the user may still want.
- A migration marking imported sessions: the name and the tabs tell a copy apart already.

**Revisit if** sessions can be renamed (a renamed copy is no longer found by its name), or the picker needs a search by name.

### D158. Editing a persona's identity: the character only, checked, for tabs opened afterwards
The owner, using the release daily, asked to edit the fake identities, not the burners' ([personas.md](specs/personas.md#the-character)).

- **What is editable** is the character: its name and work, and its home's name, work, stand-in, coordinates and time zone. Not the seed, which every per-site device answer comes from: those are pinned per site and stay the same before and after an edit, and they are plausible values from the pack's buckets, which a typed value would only make less so. Burners are not editable: they are drawn fresh and gone with their last tab.
- **Checked at the boundary** (`check_character`): texts 1 to 100 printable characters, coordinates on Earth, an IANA zone name, and the zone's area holding the coordinates by a generous box. Languages are the user's first, for every persona (D45), so there is no zone-against-language rule to check.
- **Regenerate** draws at random from the pack (`IdentityPack::draw_random`), not from the seed, which would draw the same character again; per part (name, home) or whole. The coordinates, stand-in and zone are one part, so they never contradict each other.
- **Applies to tabs opened afterwards.** A tab carries the persona's identity to the engine when its view is made (D41); open tabs keep the old one until they close. Said on the page, with a line that sites which saw the old home may notice.
- **No migration for the identity:** `persona.character_json` holds the character already.
- **A symbol per persona** (the owner's second ask): one emoji or symbol before each of its tabs and in the switcher, ⚡ for every burner, the colour stripe alone when none is set. A column of its own (`persona.symbol`, migration 0025), not the existing `glyph`: that one is filled with the label's first letter for every persona (and the Android app's), so it cannot tell "none" apart. One user-perceived character, counted by hand (a base character and what joins it, or a flag's pair), without a grapheme segmentation crate; a symbol it wrongly refuses is the reason to add one.

Rejected:
- Handing open tabs the new identity: the engine takes it with the view, and a change mid-tab would show one site two homes within a visit.
- A time zone database for an exact zone-against-coordinates check: a dependency for a value strict mode, not built, is the only reader of.
- Editing per-site device values: they are derived per site so that no two sites can link a persona; one typed value would be shown to every site.

**Revisit if** strict mode is built (the zone check then matters: use the zone's real borders), or the engine can be given a tab's identity again.

### D156. Import from another browser: every profile, open tabs as saved sessions, sign-ins and passwords only where Windows opens them
The owner's switch to Renegade as their daily browser ([tabs-and-omnibox.md](specs/tabs-and-omnibox.md#bookmarks), [site-data-and-vault.md](specs/site-data-and-vault.md#import-export-health)).

- **Every profile.** Chromium's family lists its profiles in `User Data/Local State` (`profile.info_cache`); each one with a `Bookmarks` or `History` file is a source, named after the browser and, when it has several, the profile. Every Firefox profile with a `places.sqlite` is one, the one used last first. "Import everything" runs every kind from every source; one source with chosen kinds is the other way. Nothing runs but on that click.
- **Open tabs become saved sessions,** one per window, named "Tabs from <browser>": a browser with 200 tabs does not open 200 pages at once, and the sessions feature (the list, the address bar's search, reopening) already does the rest. Chromium's last session is the newest `Sessions/Session_*` (SNSS commands replayed: a tab's window, place, selected navigation, pinned; closed tabs and windows left out); Firefox's is `sessionstore-backups/recovery.jsonlz4`, else `sessionstore.jsonlz4` (`mozLz40` and one LZ4 block, unpacked by twenty lines here). While the browser runs, that is what it has open.
- **Sign-ins are cookies, put into the persona the user picks** (the first by default) through a new engine call, `Engine::set_cookies`, which opens the persona's jar if no tab has and sets each with CEF's cookie manager: no tab or DevTools session needed. Firefox's `cookies.sqlite` is plain (containers' cookies left out). Chromium's values starting `v10` are AES-256-GCM under the key in `Local State`, which DPAPI opens for this Windows user; `v20` values are under Chrome's app-bound key (Chrome 127 and later, Edge too), which only the browser's elevated service opens. Those are counted and never read: the reply says "Chrome protects its sign-ins (n cookies): sign in again in Renegade". Measured on the owner's machine (counts only): every Chrome and Edge cookie was `v20`, so no sign-in comes from them today; Firefox's would.
- **Passwords straight from the browser** go into the vault like a CSV's rows: Chromium's `Login Data` under the same key rules (on the owner's machine the older ones are still `v10`, the newer `v20`), Firefox's `logins.json` under the key in `key4.db` (NSS: PBKDF2-SHA256 of SHA-1 of the global salt and the password, AES-256-CBC; the logins in Triple DES or AES-256-CBC). With a primary password set the check does not open with an empty one, and the reply sends the user to Firefox's CSV export; protected Chromium passwords get the browser's export steps.
- **Never a bypass:** no elevation, no injection into the browser, no copy of its service's key. Files are read from temp copies (removed when done); a locked file (a running Chromium holds `Cookies` shut) says to close that browser. Decrypted values live in `Zeroizing` buffers, `Cookie` and `Login` zeroize on drop, neither has a `Debug` that shows a value, and the log has counts only (and the browser's name, not the profile's, which may be a person's). No network.
- **RustCrypto's `aes`, `cbc` and `des`** (MIT or Apache-2.0) for Firefox's CBC ciphers, which ring lacks; ring does AES-GCM, PBKDF2 and SHA-1.
- Autofill addresses and cards are not imported: the vault keeps one identity of the user's own, typed in Settings, and no cards.

Rejected:
- Opening the tabs as tabs: hundreds of pages loading at once, in a persona the user may not have meant.
- Setting cookies through DevTools (`Network.setCookies`) on a tab of the persona: it needs a tab in that persona, open.
- Chrome's app-bound key through its elevation service or by reading the browser's memory: a bypass of a protection the user's browser chose.

**Revisit if** Chrome offers an export of sign-ins, or Edge drops app-bound encryption.

### D157. One page for the new tab and home: cards over Shield, personas, history, restore and import
The owner, on their first day with the release build: the new tab (the mark and one line) was "awful"; they asked for cards for Shield, the identities, latest and frequent pages, restore buttons, and an import they could find ([experience.md](specs/experience.md#new-tab-page)).

- **`renegade://newtab/` is the home page.** There is no separate home page or home button, so one page serves both.
- **Its own commands, answered only to itself.** The page gets a small RPC (`get`, `go`, `newTab`, `unshelve`, `resumeSession`) checked like Settings' (the main frame of the page itself), not Settings' RPC, which can import, export and change everything.
- **Shield's counts are a setting**, `shield.blocked` ("total day today", the UTC day), counted where the shield button already counts a tab's blocks and written at each page start when changed: no migration, one small write a page, at most a page's counts lost in a crash. Burners' blocks count too: a number, not a site.
- **Recent and Frequent come from renegade-nav** (`History::recent`, `History::frequent`): the pages kept, by last visit; the destinations, by habit, opened as the address bar's `home` opens them. Forgotten, expired and never-suggested places stay out, as in the address bar.
- **Restore is the shelf and the saved sessions.** The last session (every window and tab) already comes back at each start, so there is nothing else to restore; the card says so.
- **Import has its own Settings section**, "Import from another browser" (navigation: Import), instead of a row under History and bookmarks; the new tab leads with it while the history has fewer than 20 pages, then keeps a small link.

Rejected:
- Giving the page Settings' RPC: far more power than a page seen every few minutes needs.
- A migration with a table of daily counts: nothing reads more than today and the total.
- A separate home page and home button: a second page to keep in step for no gain.

**Revisit if** the owner wants a per-site or per-day Shield history, or a home page of their own (a URL).

### D162. A page's clicked, sized popup is a window of its own, with its opener
The owner, on their first day with the release build: "Continue with Google" on Figma showed "Unable to get profile information from Google"; Edge signs in. Cause: every `window.open` became one of our tabs (`on_before_popup` cancelled it and asked the app for a tab), so the page got `null` back and the Google page had no `window.opener` to post its answer to. Google Identity Services, Microsoft's and Apple's sign-in and payment providers all work that way, so every popup sign-in was broken, not only Figma's. Shield and the identity layer were not involved.

- **Which popups:** `WindowOpenDisposition::NEW_POPUP` (the page gave a size) with a user gesture. Without a click, and for links and plain `window.open`, it stays a tab as before. No site is named.
- **A browser with its opener** in a plain Views window of ours, as a native child that fills it (`renegade-engine-cef/src/popup.rs`). Seen live: given a parent window, a Chrome style popup becomes that window's child (it landed inside Renegade's window); given none, it is Chrome's own tabbed window, with Chrome's menu and new-tab button. CEF reads the child's initial rectangle as DIP and scales it again, so the browser is fitted to the window's client area once it exists.
- **Same persona, same Shield:** a popup shares its opener's request context, so its cookies are the persona's and station 2 checks its requests. It gets a copy of the opener tab's `extra_info`, so identity layer 2, the page agent and the scriptlets run in it.
- **The title starts with the site** (`accounts.google.com — Sign in`), as there is no address bar.
- It closes by itself (`window.close`), by its close button (the page may ask first), or with its Renegade window; quitting waits for it.
- Checked live: a local page's `window.open` returns a handle and its child's `postMessage` reaches the opener; Figma's "Continue with Google" opens Google's page in such a window with `window.opener` set (600 × 600 DIP, as Figma asks). The sign-in itself needs a Google account: the owner's hand check.

ponytail: the popup is not a tab. No identity layer 1 (cores and location are the machine's there), no ledger of its own (its requests are checked with no tab, so the Shield count leaves them out), no vault fill, no Renegade shortcuts, and it is not kept above its opener's window.

Rejected:
- Leaving the popup to Chrome (no parent): Chrome's tabbed window, outside Renegade's control.
- A pack of sign-in sites allowed real popups: the mechanism names no site, and every popup sign-in needs it.

**Revisit if** a popup needs the vault or identity layer 1, or popups get abused: then a tab view that keeps its opener (Views tabs, not D16's windowed ones).
### D160. No title bar: the first row is one, with the window's buttons drawn by the shell
The owner, on their first day with the release build: the native title bar above the sidebar showed only the name and the mark, a row of empty space; "make it work like Edge". They also asked for a New window button.

- **A frameless Views window** (`WindowDelegate::IsFrameless`). Views keeps `WS_THICKFRAME`, the minimize and maximize boxes and the system menu, so resizing from the edges, Aero snap (dragging to an edge, Win+arrows), Alt+Space and the taskbar's and Alt+Tab's title ("Renegade") stay Windows' own.
- **The shell says where the title bar is**, with CSS `-webkit-app-region: drag`: the tab strip while it shows, else the top bar, and the sidebar's brand row. Tabs, buttons, fields and panes are cut out (`no-drag`). The engine's drag handler on the shell hands the regions to the window (`Window::set_draggable_regions`); the shell fills its window, so its coordinates are the window's. A tab's own regions are ignored: a page never moves the window. Double-click and the right-click system menu on a drag region are Windows' own.
- **The window's buttons are the shell's**: minimize, maximize or restore, close, at the end of that first row, 46 DIP wide like Windows' own, close red on hover. The app sends them to the engine (`Engine::window_button`); close goes through the window's normal close (its tabs to the shelf, or quit if it is the last). The shell hears whether the window is maximized from the app's state, for the restore icon.
- **A frame of 4 DIP around the page while not maximized.** Views takes resizing from the window's outer pixels, but the page is a native child window of its own (D16) that would take the mouse there instead. The shell keeps a 4 DIP margin around `#content` where the page meets the window's edge, so the edge stays the window's. Maximized or full screen, the page goes to the edge.
- **New window** sits under New tab at the sidebar's foot (an icon after New tab on the strip), the same as Ctrl+N (D141).

Rejected:
- Keeping the native frame and drawing into its caption (`DwmExtendFrameIntoClientArea` with our own `WM_NCCALCSIZE` and `WM_NCHITTEST` under Views' own handling of both): Chrome's way, but a subclass fighting Views' window procedure, where CEF's frameless mode is a supported path.
- Snap layouts on hovering maximize, for now: Windows shows them only when the hit test answers `HTMAXBUTTON`, so the button would have to be non-client, with its clicks and hover handled in a window subclass. Win+Z opens the same layouts.
- "New window as" a persona: Ctrl+N and the button open the window as the showing tab's persona, and the new tab page's identity cards switch from there.

**Revisit if** Views ever answers `HTMAXBUTTON` for a frameless window's button (snap layouts would come free), or the 4 DIP frame bothers: a subclass answering `HTTRANSPARENT` from the tabs' windows at the edge would let the page reach it.
### D159. Many tabs: a scrolling strip, site icons kept by host, twelve group colours, Triage that stays put away
The owner, a power user with 50 tabs and more, on their first day with the release build: the horizontal strip squeezed 40 tabs to a letter and a bracket each, no tab had its site's icon, a group had five colours to pick from (three of them near the same orange), and Triage's × did nothing.

- **The strip scrolls instead of squeezing.** A tab shrinks to 96 px (an icon and a few letters), then the strip scrolls: the wheel, two arrows that show only while tabs are out of view, and an "All tabs" button that opens a pane in the sidebar (the page's window covers the rest) with a field that finds a tab by title or address. The showing tab is scrolled into view whenever another starts showing. Pinned tabs stay icons, fixed before the scrolling part. The pin and close buttons sit on the tab (close on the showing one and under the pointer; pin in the tab's menu); the persona's stripe runs along the top edge, since a left stripe on a short tab read as a bracket.
- **Favicons never existed**: the shell showed a letter on purpose, because loading icons from the shell would fetch every site from Renegade's own context. Now the **tab fetches its own icon** (CEF's `OnFaviconURLChange`, then `CefBrowserHost::DownloadImage` in the tab's request context, its persona, past Shield), at 32 pixels, as PNG (`EngineEvent::FaviconChanged`). The app keeps the last icon per **host**, in memory and in `favicon` (migration 0026), and the shell shows it from `renegade://shell/favicon/<host>?<n>` (the number changes with the icon). Per host, not per tab, so a tab not loaded yet (restored, resumed from a session, imported) shows its site's icon. An import also reads Chromium's `Favicons` for the hosts of the tabs and pages it brings.
- **Two CEF traps** (found running it): the icon list CEF hands `OnFaviconURLChange` reads as empty if the `CefStringList` wrapper is cloned (the clone copies the opaque list, not its pointer), so it is taken; and `CefImage::GetAsPNG` returns nothing unless its width and height out-parameters are given.
- **Icons are part of the history.** Not kept on disk for a burner's tab or with the history off; an icon goes when no history of its site is left and no kept tab (open, saved in a session, on the shelf) shows its host; Forget site takes the site's icons at once. This is the tab's own request to the site it shows, so it is no new row in ARCHITECTURE §12.
- **Twelve group colours**: ten hues and two neutrals, each a token per theme (`--group-*`) at 3:1 or more on every surface (marks, not text; `scripts/contrast.py`). The old names keep working; coral became a salmon distinct from orange and red. New groups take them in an order that keeps neighbours apart.
- **Triage's × puts the sheet away until it has something new.** It showed by itself from 25 tabs and its × only cleared "asked for", so with 25 tabs or more it never went. Now the proposals shown when it was put away (their keys) do not bring it back; a new kind of proposal does, and the "Triage tabs" command always does. For this run only.

Measured: 500 tabs cost the app about 5 ms per state sent to the shell (release); the sidebar keeps its rows and updates them in place, so it stays usable at that size without virtualisation.

Rejected:
- A virtualised sidebar list: the rows are already kept and updated in place, and the measured cost is in the app, not the page.
- Fetching icons from the app or the shell (`Engine::fetch`): another context than the tab's, and one more phone-home.
- Icons per tab in the session tables: an imported or old session's tabs would have none.
- Remembering Triage's dismissal across restarts: its keys name this run's tabs.

**Revisit if** profiles with tens of thousands of icons make the start slow (they are all loaded at start), or the owner wants Triage to stay away for days.

### D163. Renegade always opens with the last session; the store keeps the session a save emptied, and a copy of the database per start
The owner, on their first day with the release build: "I lost my last open tabs. Always, without exception, open with the last session." Their database showed the 43 tabs restored at start, then one write that replaced the session with none, then the close.

Cause: while a window closes, its tabs close `with_window` and the app saves nothing (`closing`). Any call from the shell set `closing` back to false, meant for a close a page cancelled ("Leave site?") and the user carrying on. But the shell's page calls by itself too: Chromium hides the page as its window goes, and the page reports that (`shown`), and its layout (`layout`). Such a call after the last tab had gone ended `closing`, and the save that followed wrote a session with no tab. Reproduced with the fake engine (`the_shell_hidden_as_its_window_closes_saves_no_empty_session`).

- **The shell's own reports** (`layout`, `shown`, `ready`) no longer end `closing`; a key or another shell call does, and only while some tab is left (`close_cancelled`).
- **Closing every window at once** (the taskbar's "Close all windows"): each window saw the others still there and closed its tabs as if by hand, so the session lost them all. A window now counts as the last when every window is closing; its close also marks the tabs the others are still closing `with_window`. A window whose close a page cancelled still counts as closing (ponytail: the cost is that tabs are kept, never lost).
- **Safety net in the store:** a save with no tab keeps the session it replaced, if that had tabs (`window_backup`, `tabs_backup`, migration 0027); a save with tabs drops it. A start that finds no saved tab opens the backup (`Store::session_to_restore`). So closing the last tab by hand brings it back at the next start too, as the owner asked ("always").
- **A copy of `renegade.db` at each start**, before the migrations: `VACUUM INTO <profile>/backups/renegade-<seconds>.db`, the newest 3 kept. It guards every table against the next bug of this kind; it is local, nothing is sent. `vault.db` is not copied: it holds secrets and has its own file.
- **No "start with" setting** exists; startup always restores the session, and the docs say so.

Rejected:
- Refusing any save that drops more than a few tabs: closing a trail or a group by hand does that.
- Ending `closing` on a timer: a slow close would be saved half-way.

**Revisit if** a save that drops many tabs, but not all, is found wrongly (the start's copies are the way back meanwhile), or the copies make the start slow on a large history.

### D164. Strip groups fold and stay folded, strip tabs show the persona's symbol on hover, tabs can be muted
The owner, from daily use with tabs along the top: groups did not fold there; each tab wasted space before its title, leaving one or two letters; "show the persona symbol only on hover if the tabs are on top"; and "we need a mute tab on right clicking tabs".

- **Fold on the strip.** A click on a group's chip folds it, its caret the button the keyboard reaches (`aria-expanded`). The strip still shows every tab of a folded trail (no tree there); a folded group's rows carry `in-folded-group`, which the strip hides.
- **A folded group shows its showing tab**, in both layouts, instead of refusing to fold. Before, the group of the showing tab could not stay folded, so clicking the showing tab's chip did nothing.
- **Folds are saved.** The app keeps `folded` on each group (`editGroup` takes `folded`), and the session stores it per tab row (`group_folded`, migration 0028, on `tabs` and `tabs_backup` so D163's backup keeps the same columns). Named sessions do not keep it: a session reopened is meant to be looked at.
- **Tight strip tabs.** The 20 px kept for the tree's caret before an unfolded tab, and the symbol's own slot, are gone on the strip; the symbol takes the icon's place under the pointer. The persona stays visible through the stripe along the top edge (D159), the tooltip and the accessible name.
- **Mute.** `PageCommand::Unmute` joins `Mute` (CEF's `SetAudioMuted`). The app keeps `muted` per tab, carried over when a tab moves to another persona (a new view), and not saved: a restored tab plays nothing until shown anyway.

Rejected or not built:
- **A speaker on tabs playing sound.** CEF 156 has no audible-state callback; its `CefAudioHandler` captures the stream to the handler instead (⚠ whether the sound still reaches the speakers is untested). Revisit with a spike of `CefAudioHandler`, or an engine patch (M12) that reports `WebContents::IsCurrentlyAudible`.
- **Mute site.** A sound content setting per persona's request context, with a list to undo it; more than "trivial" for this round.

**Revisit if** the owner wants tabs to come back muted after a restart (a column like `group_folded`), or the speaker for audible tabs.
### D165. Each window keeps its own tab layout, sidebar width and monitor
The owner, from daily use: the sidebar must be resizable; tabs on top or on the left per window, not for the whole browser; and the session must bring every window back where it was, on a setup with several monitors too.

- **Per window:** tabs along the top or down the side, and the sidebar's width, belong to the window (`Win`, swapped like its tabs). A **Tabs on top / Tabs on the left** button sits with New tab and New window (the sidebar's foot, or an icon on the strip); Settings › Tabs becomes "Default for new windows" (`tabs.strip`) and changes no open window. A new window (Ctrl+N, a tab moved or dragged out) takes the default.
- **Sidebar width:** a 5 DIP grip on the sidebar's edge (`#sidebar-grip`), dragged with pointer capture, or the arrow keys on it (16 DIP a press); a double-click goes back to the default (240 DIP). 180 to 480 DIP, clamped by the shell and again by the app (`sidebarWidth`). The shell sets `--sidebar`; the page's area follows through the usual `layout` report.
- **The monitor:** with each bounds change the engine reports the whole rectangle of the monitor the window is on, or fills while maximized (`display_get_matching_bounds`, `WindowBounds::screen`). Maximized, the window keeps its last normal rectangle and takes the new monitor, so a window maximized onto another monitor (Win+Shift+→) comes back maximized there.
- **Placing a window at start** is one pure function, `renegade_engine::place_window`, given the monitors CEF lists (the primary first): the saved monitor if one with the same DIP rectangle is still there, else the monitor the window overlaps most, else the primary; then moved and shrunk to lie inside that monitor's work area. It replaces `on_a_screen`, which dropped bounds that were off every screen and let Windows pick a place. All in screen DIP, as CEF gives them: a monitor whose scale changed has another DIP rectangle, counts as gone, and the window comes back inside it at its new size.
- **Saved** in the `window` row (migration 0029, additive): `screen_x`, `screen_y`, `screen_width`, `screen_height`, `strip`, `sidebar_width`, NULL for "not known" (a save from before; the default). `window_backup` gets the same columns in the same order, so D163's backup copies them with the rest.

Rejected:
- Matching monitors by device name: CEF's `Display` has none, and an id that changes when a monitor is plugged elsewhere; the rectangle is what the user sees.
- Keeping a window spread over two monitors as it was: it is pulled inside one work area (ponytail: the simplest rule that never leaves a window off-screen).

**Revisit if** a monitor that only moved in the layout (same size, another place) should keep its windows on it, or the owner wants the Settings switch to change open windows too.

### D166. Renegade can be the default browser
The owner: Renegade did not appear in Windows' list of browsers to make the default.

- **Registration** is the installer's (Inno Setup `[Registry]`, per user under `HKEY_CURRENT_USER`, removed on uninstall): `StartMenuInternet\Renegade` with its `Capabilities`, `RegisteredApplications`, and the ProgIDs `RenegadeURL` and `RenegadeHTML`, whose command is the launcher with `-- "%1"`. Links: `http`, `https`. Files: `.htm`, `.html`, `.shtml`, `.xht`, `.xhtml`, `.pdf`, `.svg`, `.webp`. The portable zip and development builds register nothing (a registration pointing at a folder that moves breaks).
- **The running instance:** the second start's command line reaches the first through Chromium's process singleton (`on_already_running_app_relaunch`, which only brought the first window forward before), as `EngineEvent::Relaunched { args, cwd }`. The app opens the links as tabs of the first persona at the end of the window the user was in (`home`), and brings that window forward.
- **Untrusted input:** every command-line argument, at start and at a relaunch, passes `outside_url`: `http`, `https`, `file`, or the path of a file that exists, made a `file` URL. Never `javascript:`, `data:` or Renegade's own pages. `parse_args` treats everything after `--` as a link, so a link cannot pass as `--profile=`.
- **Settings › General › Default browser:** the user's choice for `http` read from the registry, and a button to `ms-settings:defaultapps?registeredAppUser=Renegade`. Windows refuses programs that set the default themselves (the choice is hashed), so this is as far as a browser may go.

Rejected:
- A welcome step or a nudge asking to become the default: the owner asked not to nag, and the Settings row is enough.
- Opening links as the persona last active: a link from outside carries no persona; the first persona is the predictable one.
- `mailto`: Renegade handles no mail.

**Revisit if** links from outside should go to a persona picked by site (D13's site memory), or the second start's slow path (it opens the database and packs before Chromium hands over) is noticeable when clicking links.

### D167. Recently closed windows
Closing a window that was not the last put its tabs on the shelf one by one: its groups, layout and place were lost, and putting it back meant a click per tab. Edge and Chrome keep a closed window whole.

- **When:** the engine emits `EngineEvent::WindowClosing(shell)` when a window that is not the last starts closing with tabs (`can_close`, before it closes them). The app keeps that window's session then (`window_session`, the same as the saved session's), and its tabs no longer go to the shelf. On `WindowClosed` the window joins the recently closed, newest first. The snapshot is taken before the tabs close because they close one by one afterwards, each looking like a close by hand. A second try after a page cancelled the close keeps the first snapshot.
- **Kept** in `closed_window` and `closed_tabs` (migration 0030, additive), copies of the `window` and `tabs` columns as D163's backup is, so `read_session` reads them; their place in the list is their `position` and `window` (0 the newest), and each closed tab carries its window's `closed_at`. The last 10 (`CLOSED_WINDOWS`); none while the history is off; expired with the history's keeping period, like the shelf.
- **Ctrl+Shift+T** (rebindable) opens what closed last: the shelf's newest tab or the newest closed window, by time (`shelved_at` against `closed_at`). It is Chrome's key, which Renegade had left unbound.
- **Lists:** the sidebar's Closed windows section and the home page's Restore card (windows above tabs), each window named by its showing tab and its tab count. A window opens as at a start (`restore_window`): where it was, on its monitor when still there (D165), in front.
- **Cancelled close:** a page's "Leave site?" that cancels and a user's key or click in the window drop the snapshot; the tabs that closed before the page asked are gone, as with the last window (D163).

Rejected:
- Rebuilding the window afterwards from the shelf: the shelf keeps no group, layout or bounds, and the tabs would show in both lists.
- Keeping closed windows as JSON: the store has no serde, and the session's own tables and reader already fit.
- Listing closed tabs and windows together in one sidebar section: the shelf groups by trail, which a window's tabs do not share; two sections stay simpler.

**Revisit if** the cancelled-close case loses tabs in practice (put the tabs already closed on the shelf), or the owner wants closed windows in a menu with tabs along the top beyond the home page.

### D168. The repository goes public
2026-11-30, the owner's decision. `flamacore/renegade` and `flamacore/renegade-packs` are public, and v0.1.0 is the first download: a Windows x64 installer and a portable zip.

- **What is public:** this repository with its whole history, and the packs repository.
- **The downloads ship our own CEF build** with H.264, AAC and HEVC (D149). That is why the Release workflow stays by hand: a GitHub runner has only stock CEF. The release is packaged locally (`scripts/package.ps1 -Release -Sign` with `CEF_PATH` on our engine) and its installer and zip are uploaded to the tag's release by hand.
- **Self-signed for now** (D130): the launcher and installer carry the pinned self-signed signature, so SmartScreen warns ("Windows protected your PC", unknown publisher). The README says how to get past it.
- **CI on:** `ci.yml` runs on every pull request and push to `main` again (public repositories' Actions minutes are free).
- **Packs source on:** `SOURCE` in `packs.rs` is `https://raw.githubusercontent.com/flamacore/renegade-packs/main/`, the repository's layout as is (`<name>/manifest.json`, `.sig`, files); ARCHITECTURE §12 names the host. A pack the repository has no folder for yet fails its check with a 404 and keeps its built-in copy.
- **App updates still off:** the built-in update source stays empty (O11 stays open): GitHub's release assets have no folders, and the update tree has `files/` and `patches/`. A new version is installed from its installer.
- **Settings › About** links to the source: the workspace's `repository` is set (D112), as AGPL wants.

Rejected: building the release in CI on stock CEF (no codecs, so Vimeo, Twitch and Instagram videos would not play); a flattened update tree on release assets now (a change to the release tool and the updater on release day; O11 keeps it).

**Revisit if** the Release workflow can reach our engine build (then trigger it on pushed `v*` tags), the update tree gets a home (set the built-in update source; done, D169).

### D169. App updates from GitHub release assets
2026-11-30. Closes O11. Renegade updates itself from its repository's GitHub releases, from 0.1.1 on.

- **Flat names:** the release tool writes its output flat by default, each path of the update tree as one asset name (`release::asset_name`: `/` becomes `__`, any byte GitHub would rewrite becomes `_` and two hex digits, a leading or trailing `.` included; reversible, so no two paths collide). `manifest.json`, its signature and the installer keep their names. `--tree=yes` writes the folders, for a fork's server or a local check.
- **The manifest is unchanged:** its URLs stay the tree's paths, and the client maps them to asset names only for the built-in source. Older and newer clients read the same manifest, and an override keeps the folder layout.
- **The built-in source:** the manifest and signature from `releases/latest/download/`, each file and patch from `releases/download/v<the manifest's version>/`. Each release carries its full files and its patches from the three before it, so nothing is fetched from an older release. GitHub redirects to `release-assets.githubusercontent.com`; the engine's fetch follows, and the manifest signature, hashes and the installer's signer (D130) are checked as before. ARCHITECTURE §12's row names the hosts; Settings › Updates › Off stays the switch.
- **Installers first (0.1.2):** GitHub lists a release's assets by name, without case. A flat name of a path in a folder starts with `update__`, and the manifest is `update-manifest.json`, so `renegade-…` (the installer and the zip) heads the list. 0.1.1 had the old names and was never downloaded; 0.1.2 supersedes it.
- **v0.1.0 does not update itself:** its release has no manifest, and its client has no built-in source. Its users install the next version by hand once.

Rejected: GitHub Pages or another static host (a second place to publish to and keep, for the same files); flat URLs in the manifest itself (a fork's server would need the flat names too, and the manifest would say how one host stores files); one zip of the tree as an asset (the client would download every file to use a few).

**Revisit if** a release outgrows GitHub's 1,000 assets (about 60 files with three patches each is some 250), or the engine fetch's 64 MB limit stops a full engine DLL (about 96 MB compressed; the plan then takes the installer, which the app does not run yet).

### D170. Renegade's own installer window, in front of a silent Inno setup
2026-11-30. The owner wanted an installer "like the NVIDIA App": one borderless dark window with the logo, a big tagline, one button, smooth progress with rotating lines, and a finish screen. A restyled Inno wizard was "far away" from that, so the wizard goes.

- **The window:** `crates/renegade-installer`, a small Rust program that draws one page on Windows' WebView2 through `tao` 0.38.0 (Apache-2.0) and `wry` 0.58.2 (MIT or Apache-2.0), with `rfd` 0.18.0 (MIT) for the folder picker. The page is HTML on `ui/base.css` and `ui/logo.svg` themselves, so there are no generated images: the tokens and the mark are the same files the app uses. It has four screens: Agree and install (with Options: folder and desktop shortcut), progress, Launch Renegade / Make it your default browser, and an error with Try again. It is 760 × 480, has no title bar (its own minimize and close; drag anywhere empty), and its manifest asks for no administrator rights (Windows otherwise guesses that a file named "setup" wants them). No `unsafe`: the registry is read through `reg query`, and links and Settings open through `explorer`.
- **The install stays Inno's.** `scripts/package.ps1` appends the signed Inno setup to the window's program with a trailer (`RNGDINST`, the setup's length, the installed size), then signs the whole file. The window finds the trailer before the Authenticode signature the PE header points at, unpacks the setup to `%TEMP%`, and runs it with `/VERYSILENT /SUPPRESSMSGBOXES /DIR=… /MERGETASKS=…`. Per-user install, the registry (D166), `ChangesAssociations`, the shortcuts, `current.json` with `previous`, the `icacls` grant and the uninstaller all stay as they were and as they were tested.
- **Progress** is real: the bytes in the new version's folder against the installed size from the trailer, polled every 150 ms. A reinstall of the same version starts full, so its bar jumps; the setup's exit code says when it is done or failed.
- **No WebView2** (an old Windows 10 without Edge's runtime): the window runs the setup with Inno's own wizard, in its built-in dark style. Uninstalling also shows Inno's dark style.
- **Make it your default browser** opens `ms-settings:defaultapps?registeredAppUser=Renegade`. The button is hidden when Renegade is the default already. It is an offer the user clicks at the one moment they chose Renegade, not a nag: D166's rejected welcome step and nudge stay rejected.
- **Words:** "Make the internet free again.", "Protect your identity and your privacy.", "No ads. No trackers. No cookie banners.", "Renegade reports nothing to anyone."
- **Flags:** `--preview[=options|progress|done|error]` shows the window with no payload and installs nothing (for screenshots and design work, `cargo run -p renegade-installer -- --preview`); `--dir=<folder>`; `--install` starts at once, for a later updater that runs the installer.
- **Licence (owner, please check):** `webview2-com-sys` links Microsoft's `WebView2LoaderStatic.lib` from the WebView2 SDK, which is distributable but not free software. We take it as GPLv3's System Library exception: the loader only serves to use the WebView2 runtime, which is part of Windows 11 and of current Windows 10. If the owner wants no doubt there, the same window can be drawn with `egui` (all MIT or Apache-2.0), at the cost of hand-drawn widgets and a larger program.

Rejected: restyling the Inno wizard (its own controls and layout show through; the owner's verdict); drawing the window in Inno's Pascal `[Code]` (no anti-aliased text or gradients, colours ignored under its dark style); installing directly without Inno (the registry, shortcuts, uninstaller and their removal rewritten and retested for no gain the user sees); CEF for the window (the payload is CEF, but starting it before it is installed means unpacking 400 MB first).

**Revisit if** the updater runs the installer itself (pass `--install --dir=`, and check the signer first, D130), the WebView2 loader's licence is judged not to be a system library (move to `egui`), or the release outgrows reading the whole setup back out of the program (about a second for 146 MB).

### D171. Spaces: named sets of tabs, one per window, parked in the session
2026-11-30. The owner asked for Spaces: "saved sessions into a name & profile", switched quickly in a window, "nothing technical, more of an organization feature". The reference was a slim row of round icons at the sidebar's foot.

- **A space** is a name, an emoji or symbol, one of the twelve group colours and an optional persona that new tabs in it open as (Ctrl+T, the new tab button, a new window's first tab; links still open as their tab's persona). It holds its own tabs, trails, groups and pinned tabs, as a window's session does.
- **One space a window, one window a space.** A window always shows one; asking a window for a space another shows brings that window forward. New windows take an empty space no window shows before making one, so Ctrl+N and closing windows do not pile up spaces.
- **Parked, not running.** The spaces no window shows keep their tabs as saved tabs, created only when shown and loaded only when they show, as restored tabs. A switch is as quick as a restore; nothing of a parked space uses memory or the network.
- **One save path.** A parked space is a session entry like a window's, with `parked` set and no window, written by the same `save_session` in the same transaction as the windows, so D163's backups and the crash safety cover it. Each window row says its space. The backup's "the session emptied" counts only the windows: closing the last window's tabs still keeps them while parked spaces hold theirs. The spaces' own list (`space` table) is written whole on each change; a parked set whose space is missing gets a space at the next start, so a crash between the two writes loses no tab. Migration 0031 is additive.
- **Closing a window parks its space**, and the window is still kept among the closed windows (D167); reopening it shows the space as it is now. A window kept from before spaces, or whose space was deleted, comes back in a new space.
- **Delete puts the tabs on the shelf** under the space's name (rule 7: nothing silently dropped). The last space stays.
- **Alt+1 … Alt+9**, rebindable. Ctrl+1 … 9 are the tabs'; Ctrl+Alt+digit is AltGr+digit on German, Turkish, French and other layouts, which types `#`, `$`, `{` and `[`.
- **Coming in:** the open tabs become "Main"; other windows each get a space of their own. Named sessions stay, with "Open as a new space".

Rejected: keeping every space's tabs alive (memory and network for tabs nobody sees); spaces shared by windows, as some browsers do (the owner asked for one window a space, and a tab cannot be in two windows); a space as a named session (the session list stays what the user saved by hand, and switching would mean saving and reopening); deleting a space whose window closes empty (a space the user made would vanish; reusing empty spaces for new windows caps the count instead).

**Revisit if** switching needs to be instant for a large space (keep the last space's views hidden instead of closing them), spaces should hold their own persona defaults per site, or a space should follow the user to Android.

### D172. Downloads: a list of 90 days in the store, on a page of its own
2026-12-01. The owner: "We need a proper downloads pane where we see past downloads as long as 90 days and access our downloads, see their progress etc." Until now the list was this run's only, at the bottom of the sidebar.

- **Kept in the store.** One row a download (migration 0032, additive): address, file name, path, size, MIME type, the site of the page it came from, the persona, start and end, and state (in progress, done, failed, cancelled, removed). Written when it starts and when its state, name or place changes, never on progress. At start, rows begun more than 90 days ago are deleted, and a row left in progress is failed. Pruning, Clear and Remove never touch the file. 90 days is fixed, not the history's setting: the owner asked for 90, and a downloads list is looked at for files, not for habits.
- **A page, not a pane.** `renegade://downloads/`, from Ctrl+J and a toolbar button that shows a ring of the running downloads' progress from this run's first download. The shell's places for lists are the sidebar's sections (shelf, sessions, closed windows) and the top bar's popups (D146). Neither fits 90 days of rows with a search: the shell's state goes to every window on every change (every progress report, with 90 days of rows in it), the sidebar is narrow and hidden with the strip, and the popups close on any click elsewhere and are sized to their content. A page has room, find, scrolling and the keyboard, like Settings, and Chrome and Edge do the same (`chrome://downloads`). The sidebar's list goes; the button and the page replace it.
- **Burners** are listed while they live and never written (nothing of a burner reaches the disk); their rows leave with the burner.
- **The engine** reports a download's tab, address, MIME type, speed and pause state, pauses and resumes through CEF's `DownloadItemCallback`, opens or reveals a file by its path (so an older download opens too), and starts a download from a tab (`BrowserHost::start_download`) for Retry. Open and Show in folder left `DownloadAction` for `Engine::open_download`.
- **Not built:** dragging a file out to Explorer. The page cannot hand Windows a file cleanly; Chrome's `DownloadURL` drag format would fetch a `file://` address again, unconfirmed from a `renegade://` origin. It needs a native drag from the engine, and a spike first (rule 12).

Rejected: a sidebar section (narrow, hidden with the strip, and the shell's state pushed to every window would carry the whole list); a popup (closes on a click elsewhere, too small for 90 days); keeping removed rows out of the store (a removed row is a state, and goes with the 90 days like the rest); the history's own keeping period (the owner asked for 90 days).

**Revisit if** dragging out is spiked and works, the list grows past thousands of rows (page the reply), or polling the page every few seconds shows in profiles (push changes to it instead).

### D173. Withdrawn

Withdrawn.

### D174. Mouse gestures: read from the real mouse by an engine hook, run as Shortcuts commands
2026-12-01. The owner: "Let's add Vivaldi's mouse gestures as settings." Hold the right button (or Alt + left), draw, let go; a plain right-click still opens the menu.

- **Where it lives: the engine, not the page agent.** The agent runs in the page's own world (S4: CEF gives no isolated world there) and only in web pages, so the page could forge its messages and Renegade's pages would have none. A Win32 mouse hook for CEF's UI thread (`WH_MOUSE`, this thread only) sees every tab's mouse messages before Chromium does, and only those Windows makes from the real mouse: no page script can make one, so no page can set off a gesture (rule 9). It works the same on `renegade://` pages.
- **The page keeps its right button.** The hook passes the right button's press, moves and release on untouched; after a stroke it clears the tab's context menu (CEF's `OnBeforeContextMenu`), which Chromium opens on the release on Windows. Only Alt + left's press (when that option is on) and a rocker's click are held back; a plain Alt+click is posted back to the page.
- **Reading strokes** is `renegade_engine::gesture`, with no CEF in it and tested: a move once the pointer has gone the distance mostly along one axis; one knob, the distance (Sensitivity: 16, 30 or 50 DIP), is also the shortest stroke.
- **Actions are the Shortcuts commands** (`REBINDABLE` in the app), so whatever a key can do a gesture can. Back, Forward, Reload, Stop and Duplicate the tab became commands, with Chrome's keys for the first three (Alt+←, Alt+→, F5, Ctrl+R; the app now claims them before Chromium does, with the same effect). The one action only a gesture has is the up stroke's: the link it began on in a background tab, else the top of the page; the page is asked through DevTools where the link is, and only an http(s) answer opens.
- **Settings** is one JSON setting, `shell.gestures` (no migration); a missing list is the defaults, an empty one stays empty. A new gesture is drawn on the settings page itself, through the same hook.
- **The trail** is a layered window, see-through by colour key at 70%, made per gesture and owned by the tab's window. The engine is told each gesture's name so the label shows while drawing.

Rejected: the page agent (forgeable, web pages only); a full-window transparent overlay that takes the mouse (it would take every click from the page); clearing the right button's events from the page (Vivaldi does not; pages with their own right-button handling would break); separate settings for minimum length and sensitivity (one distance does both).

**Revisit if** the hand check finds Chromium's tab windows take their mouse messages on another thread (hook that thread, or subclass the windows), the context menu opens before the release, or pages' own `contextmenu` menus after a gesture annoy (hold the release back and post a plain move instead).

### D175. Withdrawn

Withdrawn.

### D176. Layer 3 never refuses a site's own scripts: `shield-core`'s `owners.json`
2026-12-01, the owner's report that Reddit videos still failed on our engine with the codecs (D149). Not the codecs: on a fresh profile the video plays in the debug and the installed release form (frames and audio decoded, MSE with H.264 and AAC too). The owner's profile held an automatic recipe, `auto:reddit.com:1`, `||www.redditstatic.com/js/concat^$script,domain=reddit.com`: layer 3's attribution had seen Reddit's script bundle put back an element a list hid and, `redditstatic.com` being another registrable domain than `reddit.com`, refused it as a third party's script. That bundle carries the player, so no video loaded.

- **Who owns what is site knowledge (rule 4):** `owners.json` in `shield-core` lists groups of sites one owner serves its own code and media from (Reddit, Google and YouTube, Meta, X, Twitch, Amazon, Microsoft…). `reinsert::refusal` treats a script of the page site's group as the site's own and refuses nothing (the ledger still names it). Only static, script and media hosts: no ad or analytics host of the same company (`doubleclick.net`), and no host where anyone may put files (`amazonaws.com`, `googleusercontent.com`), or an ad there would pass as the site's own.
- **Cleanup:** at start, `Recipes::forget_own_refusals` takes such refusals out of each site's `auto` recipe in use, as its next version, or deletes the recipe when nothing is left; logged. So a profile that learned one recovers by updating.
- **The packs repository** carries `owners.json` (and `sponsorblock.json`) from `shield-core` version 2 (2026-12-02), and the seed copy is that version. Version 1 lacked both; it was never refused only because it was the seed's own version and so never fetched.

**Revisit if** a site's own host also serves its ads (the ledger then names a script that stays allowed), or a name heuristic (`reddit` in `redditstatic`) would cover enough without a list.

### D177. Page translation: on this computer by default, Renegade's AI on request, no web translator
2026-12-04. The owner: "Let's add that 'Translate this page?' feature to the top bar the same way almost all other browsers have", with an option to translate with the AI when it is on, "so it uses google translate (or whatever other library others use) or actual AI translation". Spec: [translate.md](specs/translate.md).

- **The default translator runs on this computer: Bergamot**, the engine and models of Firefox's translations (WASM, MPL-2.0, which AGPL-3.0 code may use), a model of some tens of MB downloaded once per language pair. Google Translate, or any web service, is not offered: it would send the text and address of every page translated to a third party (rule 10). The model download is a new connection of the app's own: a row in ARCHITECTURE §12 and an off switch come with it. It lands in the next pull request; this one builds the rest.
- **The AI translates when the user says so** (Settings › Languages, *Translate with AI*, off by default) **and may read pages**: a local model, or a cloud provider the user already allowed parts of pages (`pageSnapshots`, the kind the job is logged under). No new consent: translation is one more use of "parts of pages", and its wording now says so. Never in a burner's tab.
- **The model's output is text, checked** (rule 9): a JSON object of exactly as many strings as were sent, each dropped if empty, far longer than its original, or holding markup its original did not; put back as text nodes and attribute values, never HTML. The page's strings go to the model as untrusted content.
- **Detection is local, by `whatlang`** (MIT, one small dependency, no model to download) over a sample of the page's text, which wins over the page's `lang` when it is sure; the attribute otherwise. The languages Renegade names and offers are the new `translate` pack's (rule 4).
- **The offer is a pane like the save-login offer**, which takes no focus, with a translate button in the top bar to open it again: the shell's panel popups (D146) take the keyboard, which an offer that comes by itself must not.
- **Translations arrive later than an answer can**: `Engine::tell_agent` sends a message to a tab's main-frame agent at any time (the renderer already passed every agent message to the agent's answer function).
- **In place, in the page's own world**: the agent's library `translate.js` changes text nodes and attributes only, keeps the originals and puts them back. The page could see and disturb it, as it can the agent (S4); it only ever gets text back.

Rejected: Google Translate's web widget or API (a phone-home with page text and addresses; a key or Google's script in every page); Chrome's own translate component (Google's servers, and not in CEF); asking the AI for HTML (rule 9); a panel popup for the offer (it would take the keyboard from the page); `lingua` or CLD3 for detection (far larger for the same answer on a page's worth of text).

**Revisit if** Bergamot's WASM build cannot run in Renegade's own pages (then a native build through its C++ library, in the engine's process), or a language pair the owner needs has no model.

**On this computer, as built (2026-12-04).** Bergamot's wasm, Mozilla's glue for it (`bergamot-translator.js` from the Firefox release the wasm record names; engine 4.0, Firefox 144) and the models (version 3, between English and the pack's languages, 93 pairs) are what Firefox downloads from Remote Settings; `scripts/translate-models.py` writes the `translate` pack's `models.json` from there. Checked: the glue runs the wasm in Chromium without SharedArrayBuffer (SIMD only), in a worker of `renegade://shell` whose response allows `'wasm-unsafe-eval'`; a worker there may load `renegade://shell/` files (the engine counts its requests as the shell's). The files are zstd: unpacked in Rust with `ruzstd` (MIT, pure Rust), checked before and after. Each window's shell has its own worker (simplest; one shared worker if memory with many windows says so). Mozilla's attachments host refuses a Chromium user agent (406), so the files come from Renegade's copy: D178.

### D178. The on-device translator's files are Renegade's copy, on the packs repository's releases

**Context.** O24: Mozilla's Remote Settings attachments host (`firefox-settings-attachments.cdn.mozilla.net`), where Firefox gets Bergamot and its models, answers 406 to any user agent with "Chrome" or "AppleWebKit" in it, which the engine's network sends.

**Decision (the owner, 2026-12-04).** Renegade keeps a copy of the files, unchanged, as assets of a release of the packs repository (`flamacore/renegade-packs`), tagged `translate-models-<date>`, each under the name Mozilla stores it by; the release carries the MPL-2.0 text (`LICENSE`) and a `NOTICE.md` naming where the wasm and the models come from and their licence. The `translate` pack's `models.json` points there; its hashes stay Mozilla's, so the app checks the copy against what Remote Settings published. `scripts/translate-models.py --download=<dir>` fetches every file from Mozilla (with its own user agent), checks it and writes the release's files; the first copy is [translate-models-20261204](https://github.com/flamacore/renegade-packs/releases/tag/translate-models-20261204), 282 files, about 1.8 GB.

**Rejected.** Sending Renegade's own user agent on these downloads: an engine change, and it works around a block Mozilla seems to have put there on purpose.

**Revisit if** the copy's traffic outgrows GitHub's releases, or Mozilla's host answers Chromium.

### D179. Access controls are never bypassed; marketing claims say what is true; notices ship with the app
2026-12-04. An outside legal audit asked for three things: genuine access controls respected by every feature that hides, rebuilds or rewrites; no absolute guarantees in the copy; and the third-party licences fulfilled in what Renegade ships. Spec: [shield.md, Access controls](specs/shield.md#access-controls).

- **An anti-adblock wall may be refused; a login or subscription gate never.** A wall that asks the user to allow ads is a request, and Shield may hide it as before. A gate that asks the user to sign in or pay is an access control, and nothing in Renegade hides, removes, unclamps or rebuilds around it. Content counts as restricted when the page says so (schema.org `isAccessibleForFree` false, on the page or a `hasPart`, in JSON-LD read as text or in microdata), when the overlay is a gate (a password field, or a `gates` phrase of the `shield-core` pack's `walls.json`, rule 4), or when the server did not send it in clear.
- **One guard where every path goes through.** `renegade_recipes::restricted` is checked in `extract`, which every rebuild calls (a kept extractor, the model's trial, a link followed out of a rebuilt page), and at Forge's and Reforge's capture, so no model is asked about such a page. In the page agent, `restricted()` stops every recipe step and the verifier's wall and scroll fixes, and `gate()` keeps `remove`, `hide`, the verifier and Cookie Monster's last resort off a gate on any page.
- **`reveal-json` is removed.** The step filled a container from the page's JSON-LD `articleBody` or an inline state object: text the page itself does not show, which is how such content stays behind a gate. It has no use that is not a bypass. The validator refuses it; a stored recipe that has it no longer validates.
- **The prompts say it too**: Forge's and Reforge's instructions to the model forbid working around a login or subscription gate. A prompt is not a guard (rule 9); the checks above are.
- **O21's option (a)** (hide a consent-or-pay wall) is ruled out where the wall is a subscription gate.
- **Copy says what Renegade does, not what it promises.** "Blocks ads and trackers", "built to keep pages working"; no "never", "always", "every" or "no ads, ever" about blocking or privacy; the outbound connections and the optional cloud AI are stated with a link to ARCHITECTURE §12.
- **Notices ship.** `THIRD-PARTY-NOTICES.md` (the engine's, the lists', the scriptlets', autoconsent's, Bergamot's and its models', the fonts', the Rust crates') goes into the package, and the app shows it, with Chromium's own credits, at `renegade://licences` (About › Licences). Each pack's README names its sources' licences.

Rejected: a per-site list of paywalled sites (rule 4 would allow it, but a list is always behind, and the page's own mark is the better signal); refusing Forge and Reforge on whole sites with a gate somewhere (it would lose the ad fixes on their free pages).

**Revisit if** a site marks free content as restricted and users lose the rebuild there (then the user may still read the original), or sites gate content without any mark the agent can read (then more `gates` phrases, not a bypass).

### D180. Renegade is the owner's personal project, under `flamacore`
2026-12-04, the owner's decision. Renegade was published by the owner's company; it is now their personal project.

- **Where:** the repositories move to the GitHub user `flamacore` (`flamacore/renegade`, `flamacore/renegade-packs`), the site to `flamacore.github.io/renegade`. The app's built-in update source (`updates.rs`), the packs source (`packs.rs`), the translate pack's mirror (`packs/translate/models.json`, `scripts/translate-models.py`), the docs and the tests name the new place. Copies up to 0.1.8 still ask the old addresses: GitHub redirects a transferred repository's URLs, releases and raw files included, and the engine's `fetch` follows redirects (updater.md). The update and pack keys do not change (they are not tied to the company), so those copies' signature checks pass.
- **Who:** the company's name is gone from the copyright line, the installer's publisher (`renegade.iss`; its `AppId` stays `Renegade`, so installs upgrade in place) and the site. The holder is Çağlayan Karagözler, with "the Renegade contributors" where a project name fits.
- **Impressum and privacy notice** are personal: name, postal address and e-mail under § 5 DDG and § 18 Abs. 1 MStV, the same person responsible under § 18 Abs. 2 MStV, no register or VAT lines; the Buy Me a Coffee link stays (`.github/FUNDING.yml`). The privacy notice's controller is the same person, its authority the BayLDA. AGENTS.md rule 1 has a written exception for exactly these places.
- **Code signing:** a new self-signed certificate, `CN=Çağlayan Karagözler`, made by `scripts/new-signing-keys.ps1` in the owner's certificate store; its public half replaces `packaging/signing/renegade-selfsigned.cer`, so `sign.ps1` and the release tool pin it. For users: Windows shows the new name as the publisher of the installer and launcher from 0.1.9; SmartScreen warns as before. Installed copies are not affected, since the app runs no installer yet and pins nothing at update time (D130); the manifest's signature and hashes are what they check.

Rejected: keeping the company as publisher (the owner's choice); new update or pack keys (they would strand installed copies, for nothing: a key names no one).

**Revisit if** GitHub stops redirecting the old addresses (a new repository under the old name ends the redirect: never create one), or a trusted certificate replaces the self-signed one.

### D181. A page with no background of its own is white (engine patch)
2026-12-04, from the owner's report: App Store Connect's sign-in, and other pages, showed dark text on a dark grey in dark mode, where Edge shows them white.

Found (CEF 156, Chrome style; the source in the kept checkout): every tab is a Chrome-style browser in a CEF browser view, and CEF hides that view's contents background (`SetBackgroundVisible(false)` in `chrome_browser_host_impl.cc`) so an embedder's own colour shows. Chrome's `ContentsWebView::UpdateBackgroundColor` then gives the page's widget a transparent background, which makes Blink drop the page's base colour (`SetBaseBackgroundColorOverrideTransparent`, which wins over every other base colour, DevTools' override included). A page that sets no background (Apple's sign-in sets none, on `html` or `body`) is then see-through, and what shows is the views behind it, painted in Chrome's theme: `#1f1f1f` in dark mode. Measured: a plain page with no styles is dark grey in Renegade and white in Edge on the same machine; `CefBrowserSettings.background_color`, the browser view's and its window's `SetBackgroundColor` all leave it dark.

- **The fix is a patch to our engine,** `patches/engine/opaque-page.patch`: `ContentsWebView` keeps the page's widget opaque (the theme colour, shown only before the first paint, as in Chrome) unless the document is a transparent picture-in-picture one. Blink then paints its own canvas: white, or `#121212` for a page that asks for a dark colour scheme, as every browser does.
- **Stock CEF keeps the bug.** Debug builds on stock CEF show such pages dark; release builds are made on our engine (D149, D168).

Rejected: an author stylesheet giving `html` a `Canvas` background (it stops `body`'s background from reaching the canvas, which most pages rely on); a light Chrome colour scheme on the request contexts (pages follow the browser's colour mode in Chrome, so every site would lose its dark mode); `CefBrowserSettings.background_color` and the views' background colours (tried, no effect: the transparency is decided in Chrome's contents view, after them).

**Revisit if** CEF stops hiding the contents background for child windows, or Chromium's contents view stops making the widget transparent: then the patch is dropped.
