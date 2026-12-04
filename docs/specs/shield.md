# Shield: ads, trackers, cookie banners, sponsored content

> Crate: `renegade-shield` (with `renegade-recipes` for per-site fixes). Milestones: M2 (layers 1–3, tracking, cookies, YouTube), M6 (layers 4–6).
> Engine behaviour was checked in M0 by spikes [S2](../spikes/S2-network-control.md) and [S4](../spikes/S4-injection-and-overrides.md).

## Promise

Shield blocks ads and trackers by every means it has, **and then checks that the page still works**. A blocked ad on a broken page is a failure: Shield is built to keep the site usable, and every block has a way back (the ladder). It does not catch everything, and it never works around an access control (below).

Not even Renegade's own: there is no house ad (D152).

## The six layers

Each layer handles what the one before could not. Layers 1–3 need no AI and run on every page. Layers 4–6 need AI and consent.

| Layer | What it does | Runs | Needs AI |
|---|---|---|---|
| 1. Network | Refuses requests to ad and tracking hosts, URLs and IPs before a connection opens | Every request | No |
| 2. Document | Removes or hides ad markup that still arrived in the page | Every document | No |
| 3. Script | Finds the code that injects or refreshes ads and disarms that code | When layer 2 keeps losing | No |
| 4. Forge | AI studies the site and writes a recipe tailored to it, stored and reused | On request, per site | Yes |
| 5. Reforge | AI builds a clean view of the site that keeps the content and drops the rest | On request, when 1–4 fail | Yes |
| 6. Upkeep | AI re-checks stored recipes on a schedule and repairs the ones that drifted | Scheduled | Yes |

### Layer 1: network

Where: pipeline station 2 ([ARCHITECTURE §8](../ARCHITECTURE.md#8-the-request-pipeline)). The verdict is computed in-process on the engine's IO thread, before any DNS lookup or socket for that request.

What spike S2 measured, and what it means here: asking Shield about a request costs about 2 µs; attaching a handler to a request (to block it, redirect it, edit its headers or filter its body) adds about 0.2 ms to that request; a verdict given later from another thread costs no more than an immediate one. So the filter engine is consulted for every request, and a handler is attached only when a rule matched. The check is installed on the persona's request context, because requests from shared workers and service workers never reach a tab. A service worker's own script file reaches no handler and cannot be blocked at the network; everything it then requests can.

Sources, merged into one decision:

1. **Filter lists** in EasyList/uBlock Origin syntax, compiled by the `adblock` crate: EasyList, EasyPrivacy, uBlock filters (ads, privacy, badware, quick fixes, unbreak), AdGuard Base and Tracking Protection, Peter Lowe's list, regional lists matching the user's languages.
2. **Host lists** in Pi-hole/hosts format: StevenBlack unified, OISD, HaGeZi. Loaded into the same engine as plain host rules. As built: in the `lists` pack beside the filter lists. StevenBlack's is on by default: it blocks the phone and app telemetry hosts the filter lists leave alone (on an ad-blocker test page, 86 of 130 test requests refused with the filter lists alone, about 125 with it). OISD and HaGeZi are off: they are bigger, and block every request to a name, more of sites' own included. A hosts file is marked `"format": "hosts"` and compiled as one (`0.0.0.0 name` or a bare name per line); OISD and HaGeZi are fetched in the filter syntax.

   **Wall loaders.** Host lists block on every site the hosts that anti-adblock walls load from (Ad-Shield's `html-load.com`, seen on techradar.com), and the site's script then raises its wall: a confirm dialog, then "Please allow ads on this site". The filter lists block those hosts only on the sites they name, with the fixes that go with it. So the `shield-core` pack's `wall-loaders.txt` names them, and when the lists compile, a line that blocks one of them on every site (`||name^`, `0.0.0.0 name`, a bare name) is left out; rules with options, such as a `$domain=` list, stay. Until layer 3 can defuse the walls themselves.
3. **IP lists** for ad servers reached by bare IP or through hosts that dodge name lists. Checked after resolution (resolve through the engine's resolver inside the async request callback; cache per host). Confirmed in S2: the resolver answers on the UI thread, in under a millisecond for a cached name. As found (M2 slice 14, S2 "Found in M2: addresses and aliases"): no established list of ad servers' addresses exists. The name lists' `||a.b.c.d^` rules (some 470) block an ad server reached by its address; uBlock Origin's `$ipaddress=` rules, which need the address a name resolves to, are dropped by `adblock`, none applied without its address (4 of their 42 would apply). The check through the engine's resolver is not built, and no IP list is used (D33).
4. **CNAME uncloaking.** A first-party subdomain that is an alias for a tracker (`metrics.shop.example → tracker.net`) passes name lists. For first-party subdomains not seen before, resolve the CNAME chain with our own resolver over the same secure DNS, cache it, and re-run the lists on every name in the chain. As found (M2 slice 14): CEF's resolver gives addresses only, and neither CEF nor DevTools passes on the alias chain, so this needs a resolver of our own (a new outbound connection) or a CEF patch. Decided (D33): the lists' names now, the alias chain from Chromium through a patch in M12's own build. Meanwhile the lists block known cloaked names as written: EasyPrivacy carries some 35,600, from AdGuard's cname-trackers data.
5. **Site recipe rules** ([recipes.md](recipes.md)), which override list verdicts for their site.

**Filter lists, as built.** The `lists` pack names each list, its address at its publisher and whether it is on by default; Settings › Shield switches each one on or off. The chosen lists are downloaded through the engine's own network, with no cookies ([ARCHITECTURE §12](../ARCHITECTURE.md#12-what-renegade-itself-sends-over-the-network)), at start and at most once an hour while pages load, when a copy is older than its `! Expires:` line allows (four days without one). A list stays fresh twelve hours at least, whatever its `! Expires:` line asks (one host list asks for every hour, 5 MB each time). A download that is not a filter list (empty, not UTF-8, a web page such as a captive portal's, over 32 MB) is refused and the old copy kept. A failed or refused download goes on to the list's **mirrors**, in the order the pack names them (the copies uBlock Origin or the publisher keeps on other hosts); when all fail, the list is tried again at the next check. Settings › Shield shows, for each list that is on, its publisher's host and when its copy was downloaded, or why its last update failed, and has **Update now**, which downloads every list that is on, fresh or not. The lists are compiled on a thread of their own into one engine, which replaces the running one without a restart and is cached in `lists/engine.dat`. A start loads the cache (about 20 ms for the default lists) instead of compiling (one to two seconds), so Shield blocks from the first request of the first tab. On by default: EasyList, EasyPrivacy, the uBlock filters (ads, privacy, badware, quick fixes, unbreak) and Peter Lowe's list. AdGuard Base and Tracking Protection are off: they are large (with AdGuard Base the lists compile in about 3 s rather than 1 s), and they lean on scriptlets that Shield does not have yet. Before stand-ins, one news site retried a request AdGuard Base blocks about 160 times a second; with the `noop.json` stand-in its rule names, it asks twice.

**A page itself is never blocked**, only what it loads: blocking a top-level document needs a "blocked page" with a way through (the ladder), which does not exist yet, so `$document` rules wait for it.

This gives the effect of a DNS sinkhole for everything the browser loads. It is not an OS-wide sinkhole: other apps on the machine are not covered, and the docs and UI must not claim they are.

Verdicts, mildest last, which is also this layer's **ladder**:

| Verdict | Effect | Used when |
|---|---|---|
| `block` | Request fails as if the host did not exist | Default for a match |
| `redirect` | Request is answered locally with a harmless stand-in (an empty script, a 1×1 image, a stub that defines the functions the page expects) | The page breaks without the script, or a rule carries `$redirect` |
| `allow + hide` | Request proceeds; layer 2 hides what it draws | The page checks that the request really succeeded |
| `allow` | Request proceeds untouched | Last resort, recorded as a compromise |

Built so far (M2): `block`; `redirect`, for a request whose rule says `$redirect=<stand-in>` (or that another rule blocks while a `redirect-rule` names a stand-in); and `allow` for the integrity allowlist and for everything on a site's pages while the user has paused Shield there.

**Stand-ins, as built.** The `shield-core` pack's `stand-ins.json`: uBlock Origin's own (its `web_accessible_resources`, GPL-3.0), under the names its filter syntax uses (`noop.js`, `1x1.gif`, `googletagservices_gpt.js` and the rest, with their aliases), assembled from a uBlock Origin checkout by `cargo run -p renegade-shield --bin standins`. The engine answers the request itself, before it leaves: status 200, the stand-in's type, readable by the page that asked (the origin is named when the request carries credentials), and `Cache-Control: no-store`, so that with Shield paused the real file loads. A stand-in counts as blocked on the Shield button, and a report names it `redirect`.

**Integrity allowlist.** Some requests must never be blocked whatever a list says: CAPTCHA providers, payment processors, single sign-on, bank and government identity flows. The list ships in the `shield-core` pack. A captcha that insists on loading an ad script gets `redirect`, then `allow + hide`. As built: `integrity.txt`, in the filter syntax, where every rule allows. It is narrow on purpose: the hosts and paths the flows themselves load, never a whole provider, because the lists rightly block the telemetry the same providers send (`a.hcaptcha.com`, `accounts.google.com/gsi/log`), which a host-wide entry would let through. A page's own document is never blocked, so the list names only what pages embed.

### Layer 2: document

Where: pipeline stations 5 and 6.

- **Cosmetic filters** from the same lists: a stylesheet injected at document start hides matching elements before first paint. Generic rules are narrowed to the classes and ids actually present in the page (the `adblock` crate provides this), so the stylesheet stays small.
- **Procedural filters** (`:has-text()`, `:upward()`, `:matches-css()` and the rest of the uBlock Origin set), run by a content agent in an isolated world, re-run on DOM mutations with a time budget per frame.
- **HTML filtering** (with layer 3's body filter: `adblock` does not parse these rules): for documents a rule names, a body filter removes matching elements (inline ad scripts, placeholders) from the HTML before the parser sees them. Confirmed in S2: the filter gets the decoded bytes piece by piece and may either pass them on as they come or hold the whole document and release it changed. The same filter is how a rule adds a content security policy (as a `<meta>` tag), because response headers cannot be edited.
- **Remove, do not only hide.** Hidden ad iframes still load and track. When an element is matched, its network children are cancelled too (the agent reports frame ids; station 2 refuses their requests).
- **Collapse the gap.** Empty ad containers, "Advertisement" labels and reserved-height placeholders are collapsed so the page does not show holes.
- **List-free heuristics** from the `shield-core` pack, for ads no list knows yet: frames in standard ad sizes whose source is not first-party content; elements labelled sponsored/advertisement/promoted in the languages we ship tables for; `rel="sponsored"` links; click URLs that pass through known ad redirectors. Heuristic matches are only hidden, never network-blocked, and are reported to the ledger with lower confidence so the verifier un-hides them first if the page breaks.

As built (M2): the cosmetic filters, through **the page agent**, a script of Shield's (`crates/renegade-shield/src/agent.js`) that the engine runs in every `http` and `https` frame of a tab, in the page's own world, before the page's scripts (the renderer hook of S4), with a channel to the app. It hides with constructed stylesheets (`adoptedStyleSheets`), each rule `display: none !important`:

1. **At once**, the generic rules that need no class or id (about 600 with the default lists, the same on every site). They travel with the tab when it is created, so they apply before the document is parsed: an answer from the app does not come in time, because a round trip takes 50 to 500 ms while a busy page loads, measured after its first paint (S4, "Found in M2").
2. **The frame's answer**: the agent asks for its frame's rules (the site's own, the generic ones less the site's exceptions) and they replace what it started with. A `$generichide` site gets no generic rules; where Shield is paused, nothing is hidden. Until the answer comes, a paused or excepted site has the generic rules hidden, for a moment.
3. **The names**: the agent sends the classes and ids the page uses, as they appear, and gets the generic rules those call for (`adblock` keeps them indexed by their first class or id).

4. **The site's procedural rules** come with the answer, as `adblock` parses them (its `css-validation` feature: without it they would stay CSS selectors no browser matches): `:has-text()`, `:upward()`, `:xpath()`, `:min-text-length()`, `:matches-attr()`, `:matches-css()` (and `-before`, `-after`), `:matches-path()`, a CSS selector after any of them, and the actions `:remove()`, `:style()`, `:remove-attr()`, `:remove-class()`. A rule that is a plain selector with a style goes in a stylesheet; the others run on the page a tenth of a second after it changes, a few milliseconds at a time. `adblock` keeps procedural rules for named sites only.
5. **The list-free heuristics** of the `shield-core` pack (`heuristics.json`): frames in standard ad sizes from another origin, links through ad click servers and sponsored links with a picture, as stylesheet rules that come with the tab (at once); ad labels ("Advertisement", "Anzeige"… in 17 languages) as the whole text of a small element that is not a link, button or form control, found in the text after the answer. They only hide, and only where generic rules apply (not on a `$generichide` site, nor where Shield is paused).
6. **Frames a list's rule hides are stopped**: their address becomes `about:blank` (a frame of the page's own origin is left alone), because a hidden frame still loads and tracks. A frame nothing hides any more loads again. The agent does it itself, without a round trip, instead of station 2 refusing the frame's requests: the agent cannot know the engine's frame ids, and a round trip comes too late anyway.
7. **Gaps are collapsed**: a container a hide leaves with nothing to show (no text, every child hidden) is hidden too, up to three levels up (never `body`, `main` or `article`), and shown again once it has something.

The page ledger: every rule also sets a counter (`counter-reset: renegade-<random> <n>`, a name of the agent's own that the page cannot guess), on the element it hides and not on its children, so the agent reads what hid each element from styles the engine has computed anyway, a second after load and after changes (at most twenty times a page), and tells the app: elements hidden or changed, by rule, per frame, and the frames it stopped. Heuristics are named `heuristic: …` and collapsed containers `gap: …`, so that the verifier can step those back first. The ladder is `stop a frame → hide → allow`; pausing Shield on the page or the site takes all of it back. HTML filtering came with layer 3's body filter (below). Inside web components (open shadow roots) the agent does the same: its stylesheets are adopted into every open root, found as a script attaches it (the agent wraps `attachShadow`) or in the page as the agent looks at it (roots the page's HTML declares), and put back where a component sets its own stylesheets right after (Lit does); the procedural rules, ad labels, stopped frames, the survey, the ledger, the verifier and Cookie Monster's last resort look inside them too (the last resort reads a banner's text and buttons however many roots down they are, and only what is drawn: not a root's stylesheets or a closed panel). A rule's selector matches within one root, as the browser scopes it: `.ad` does, `body .ad` does not. Closed roots are left alone: a component closes its root to keep the page's scripts out, and the agent runs as one of them. The agent shares its world with the page's scripts, which can disturb it (an isolated world is S4's open point); everything it says is checked and bounded by the app. Its own check, in a browser: [tests/agent/README.md](../../tests/agent/README.md).

### Layer 3: script

Triggered when layer 2 removes the same thing repeatedly, when the page shows an anti-adblock wall, or when a rule asks for it.

- **Scriptlets** from uBlock Origin's library, injected in the page's main world at document start: `abort-on-property-read`, `abort-current-script`, `set-constant`, `json-prune`, `no-setTimeout-if`, `no-fetch-if`, `prevent-addEventListener`, `remove-attr`, and the response-replacing ones.

  As built (M2 slice 9a, D28): the filter lists' scriptlet rules (`##+js(…)` and their `#@#+js(…)` exceptions) and the recipes', in every `http` and `https` frame, before the page agent and before any of the page's scripts. The scriptlets are uBlock Origin 1.77.0's, all 99 with their helpers, in the `shield-core` pack's `scriptlets.json` (assembled by `cargo run -p renegade-shield --bin scriptlets`). Those uBlock Origin keeps for trusted lists (`trusted-…`, 34 of them) run only from the lists the `lists` pack marks `trusted` (uBlock Origin's own) and from pack recipes; a recipe of another origin may use only the scriptlets `recipe-limits.json` names. The rules travel with each tab (about 270 KB with the default lists) and are matched in the renderer process by an `adblock` engine of their own, built once per process (about 9 ms) and asked per frame (about 1 ms). The ledger lists each scriptlet that ran (`scriptlet: set-constant("…", "…")`, arguments cut at 160 characters); they do not count as elements hidden. The ladder is `scriptlet → none`: pausing Shield on the page or the site reaches every renderer before the reload, and the page loads without them. Limits: a tab keeps the rules it was opened with, so new lists and recipe changes reach the tabs opened after them; every scriptlet runs in the page's world (uBlock Origin runs a few in an isolated one); uBlock Origin's `scriptletGlobals` has none of its values (`warOrigin`, the logger's), so the scriptlets that need them skip that part.
- **Attribution.** The content agent tags every element Shield removed. If something re-creates a tagged element, a main-world sentinel captures the call stack at the insertion point and reports the responsible script URL and function name. Shield then picks the narrowest fix that works: refuse that script (layer 1), abort it when it touches a named property (`abort-on-property-read`), or cancel the timer or observer that drives the refresh.
- **Anti-adblock defusal.** Known wall libraries are neutralised by rules in `shield-core`. Unknown walls are detected by the verifier (below) and handled by stepping down the ladder for the request the wall was testing.
- **Native response rewriting.** Because Renegade owns the network layer, it can edit API responses before the page's JavaScript exists: prune ad fields from JSON, drop ad segments from playlists. Page scripts cannot detect this the way they can detect an extension's patched `fetch`. Rules name the URL pattern and the JSON paths to remove; the body filter does it. Confirmed in S2, also for compressed responses. The first version holds the whole body, prunes it and releases it, which delays that one response until it is complete; a pruner that works piece by piece is possible if a large response ever needs it.

Every automatic layer-3 fix is saved as a recipe entry with origin `auto` so the next visit starts with it.

As built (M2 slice 9b, D29):

- **The body filter** (station 5): a response a rule names is held whole, decoded, until it is complete (up to 16 MB; a larger one goes on unchanged), changed, and released; the engine hands it to the app on the IO thread (`EngineDelegate::on_response_body`), and what was taken out goes to the page ledger. Nothing else is held.
- **JSON pruning**: from recipes' `prune` (recipes.md). A response whose address a recipe's pattern names, on a page of the recipe's site, loses the paths (`a.b`, `a.*`, `a[]` for every element, `a[?]` or `a[-]` for the elements the rest of the path is found in, taken out whole); a prefix such as `)]}'` stays. Lossless: the document is not written again, only the members and elements that go are cut out of its text, so key order, numbers and strings stay the server's own; a document that is not JSON, or nests deeper than 256 levels, stays as it is. The ledger says `pruned: <path>`.
- **HTML filtering**: the lists' `##^script:has-text(…)` rules (and `html > head > script:has-text(…)`), about 70 with the default lists: the inline scripts whose text holds the text or matches the pattern are taken out of the site's documents. `adblock` refuses these rules, so Shield reads them; which sites one applies to is `adblock`'s own matching (hosts, `example.*`, `#@#^` exceptions), each rule standing in as a hide rule for an element name only Renegade uses. Generic HTML rules and the other forms (`script[…]`, `responseheader(…)`, about 20 rules) are left out. The ledger says `html filter: <rule>`, kept with its document even when the filter is done before the page starts.
- **Attribution**: the page agent counts the elements a list's rule hides that appear after its first look at the page (as they are added, inside collapsed containers too). A rule with two such elements is watched where elements go into the page (`appendChild`, `insertBefore`, `append` and the rest, `insertAdjacentHTML`, `innerHTML`), patched only then; the next element it hides that goes in names the scripts in the call stack. Where that is plain, one script, of another site than the page's and not one the `shield-core` pack's `owners.json` names as the page site's own (Reddit's `redditstatic.com`, YouTube's `ytimg.com`; D176), at an address the filter syntax can say exactly, Shield refuses it on the site from the next load: `||host/path^$script,domain=<site>`, in the site's `auto` recipe (Settings › Shield › Site fixes, where it can be switched off or deleted). Otherwise the ledger names the scripts and nothing is refused, so a library a site's own code passes through (a framework's `append`) is never refused. The verifier's trial of an automatic recipe comes with the verifier (slice 10). At start, a refusal in an `auto` recipe of a script `owners.json` now names as the site's own is taken out (a new version; with nothing left, the recipe is deleted) and logged.
- **The ladder** is `filter → none` and `refuse → allow`: where Shield is paused nothing is filtered, watched or refused, and pausing or resuming reloads the page past the cache, so a script or an ad the page had meanwhile is asked about again.
- Not built: the content security policy a rule adds (`<meta>`), HTML filtering's other forms, streaming pruning.
- A pause on a site reaches the scriptlets of that site's **cross-site frames** too (a gap found in M3, fixed with identity layer 2, D46): a cross-site frame's own renderer process has no main frame, so the page script is given the top page's origin from `location.ancestorOrigins`. A pause on one page (not the whole site) still does not reach them: the frame knows only the top page's origin.

### Layer 4: Forge

When layers 1–3 leave ads on a page, the Shield panel offers: **"Ads got through. Let the AI study this site?"** One click; consent can be given per site or for all sites.

The Forge loop, in [recipes.md](recipes.md#forge), captures a pruned snapshot of the page and its request log, asks the model which elements are ads and how they are delivered, receives a recipe, validates it, tries it on a reload, and has the verifier judge the result. Up to three rounds. A passing recipe is stored with a **fingerprint** of the ad structure it fixed.

On later visits the recipe loads with the site. If the fingerprint no longer matches (the site changed how it serves ads) Shield asks again before re-forging, unless the user chose "always".

> As built (M6, D84): **Let the AI fix this site** (the button reads **Fix with AI** since D146) in the Shield pane, with AI on, starts the loop on the showing page ([recipes.md](recipes.md#forge), As built), with a line saying where the page goes (the AI on this computer, or the provider by name), never in a burner's tab; the click is the consent for that site, and the pane shows how the run goes. Then (D107): the "Ads got through. Let the AI study this site?" offer, with **Let the AI fix it**, after the user reports that an ad got through or when the verifier gives up on a page (with AI off, these moments are the hints, D106). Not yet: consent for all sites, the offer from other signs that ads got through. The re-ask on a fingerprint that no longer matches is Upkeep's (layer 6, As built): always on the user's click.

### Layer 5: Reforge

For sites that cannot be cleaned (ads fused into the content stream, a page that dies without its ad scripts), Shield offers: **"This site can't be cleaned. Rebuild it without the ads?"**

The AI writes an **extractor** (where the title, text, images, video, links and navigation live) and picks one of Renegade's built-in layouts (article, feed, video, product, thread, generic). Renegade renders the result at `renegade://reforge`. It is not model-generated HTML and not a per-page model call: the extractor is written once per site template and then runs without AI.

- A banner says **"Rebuilt view · Show original"**. One click returns to the real page.
- Things that need the original page (posting comments, checkout) are not rebuilt; the banner says so and links to the original for them.
- The extractor is stored like any recipe, with a fingerprint, and re-checked by layer 6.

> As built (M6, D95, D96): **Rebuild this page without the ads** (the button reads **Rebuild without ads** since D146) in the Shield pane, with AI on or when the site has an extractor, never in a burner's tab, with the line saying where a page goes before the AI reads it. The site's extractor rebuilds the showing page without the model; the first time, the model writes it from the page's outline (recipes.md, Reforge, As built). The page shows at `renegade://reforge` with the banner, and runs nothing. Then (D97): when the AI finds no fix for a site in three tries, the pane says **"This site can't be cleaned. Rebuild it without the ads?"** beside the Rebuild button; links in a rebuilt page to pages the site's extractor takes open rebuilt (the original shows while it loads), and the extractor has a fingerprint. Then (D109): when the verifier's loop guard gives up on a page that can be rebuilt (AI on, or the site's extractor takes it), the pane's line says **"This page can't be fully cleaned. Rebuild it without the ads?"** with **Rebuild** (and **Let the AI fix it** with AI on), each time. An embedded player survives the rebuild as a link to the player (D108). No hidden view (D148): Rebuild reads the page the user is on, and a link out of a rebuilt page loads in the tab, as the click asked; the hidden view is Upkeep's.

### Layer 6: Upkeep

The user chooses a schedule in Settings: off, daily, weekly, monthly, or a custom interval; plus "only when idle" and "only on mains power". With a paid API, a spend cap per run.

A run:

1. Refreshes lists and packs.
2. Takes the sites with stored recipes, most visited first.
3. Loads each in a hidden view under a burner persona, applies the recipe, runs the verifier and the ad detector.
4. Re-forges recipes whose fingerprint drifted or that now leave ads or break the page. Old versions are kept so a bad repair can be rolled back.
5. Writes a short report to the Shield panel: checked, repaired, needs attention.

> As built (M6, D98): **passive drift** only. Each page of a site with an AI fix (a `forge` recipe, with or without an extractor) is checked against the fix's fingerprint by the page agent, as the verifier's probes, once the page settles: a selector counts when it is in the page (hidden or not) or a step of the site's recipes acted on it. A page that misses more than half the fingerprint is a miss; three pages in a row (later looks at one page count once) mark the fix **drifted**, and a page that matches clears it. The Shield pane on that site then says **"This site's fix stopped working. Fix it again?"** above its Fix and Rebuild buttons: the click re-asks Forge or Reforge, and is the consent, as for a first fix. The new fix is the next version; the old ones are kept, to roll back. Settings › Shield › Site fixes marks a drifted fix: that list is the report. The drifted fixes are kept as one setting, `upkeep.drifted`. Nothing is checked or kept for a burner's tab, no connection is added and no page is loaded for it. An extractor's fields count only on the pages its `matches` patterns take (D98, amended), so a home page does not drift a fix written for articles. The fingerprint's hosts are not checked yet (a blocked request leaves no trace the agent sees).
>
> Then (D105): **Fix sites again without asking**, a switch in Settings › AI, off by default, whose line says the page's outline goes to the AI on this computer or to the provider by name. It can be switched on with a local model, or with a cloud provider once page snapshots are allowed. On, a page of a site whose AI fix is drifted starts Forge on that tab without a click, once a site in each run of Renegade, when no other run is under way. It is background work: it stops at the spending cap, and a click on Fix replaces it. Its fix is not tried by reloading the page under the user; the site's next page is the trial. Fixes only: a drifted extractor is written again on the next Rebuild click. Nothing for a burner's tab.
>
> Then (D148): **the schedule**, off by default: Settings › AI › **Check site fixes while you're away** (ARCHITECTURE §12 names the traffic). On, with AI on, each site with an AI fix is checked at most once a day, while the user has been away from the keyboard and mouse for 5 minutes and the computer is not on battery: the site checked longest ago first, one at a time. A **hidden view** loads the site's latest page from the history (with none, its home page), in the persona of the site's latest visit, never a burner: a tab in no window's list, history or session, never shown, never focused, muted. The page agent and the verifier judge the page as on a visit (above); a drifted fix is written again by the D105 rules (its switch, a local model or the page-snapshot consent, the spending cap). The view closes once the verifier has looked (or Forge has read the page), or after 2 minutes. A page of the site the user loads counts as that day's check. The report is Settings › Shield › Site fixes: each AI fix with its last check, drifted ones marked. Not built: the spec's choice of schedule and its two conditions as switches (one switch, both conditions always), refreshing lists and packs in a run (they have their own schedules), rolling a bad repair back by itself (Settings' roll back is the user's), a check in a burner persona (the site's own persona sees the page the user sees). ⚠ A hidden view's page settling before the timeout is not checked in the running app (Chromium may freeze a hidden tab, D42).

## The verifier

The part that makes aggressive blocking safe. Runs at pipeline station 7 on every page.

**Probes**, run after load settles and again after large DOM changes:

| Probe | Signal |
|---|---|
| Main document | Top frame returned an error, or the body has almost no visible text compared with the site's baseline |
| Wall text | An overlay contains "disable your ad blocker" or its relatives, from keyword tables in `shield-core` |
| Scroll lock | `overflow: hidden` on `html` or `body` while the document is taller than the viewport |
| Overlay | A fixed element covers most of the viewport with nothing under the cursor reachable |
| Script errors | Uncaught errors naming a symbol that a blocked script would have defined (`googletag is not defined`) |
| Embedded challenge | A CAPTCHA or login frame failed to load |
| Media | A `<video>` is stalled after a media-related request was blocked |
| Site probes | Extra checks a recipe declares for its site |

**When a probe fails:**

1. The culprits are the ledger entries for this page whose target relates to the failing probe (the script that would define the missing symbol; the request the wall tested; the element whose removal left the lock).
2. For each culprit, take one step down its ladder and re-test. Prefer changes that apply without a reload (inject the stand-in, un-hide); reload at most twice per page view.
3. Keep the mildest change that makes the probes pass and save it as a recipe entry with origin `verifier`.
4. If nothing passes, restore the page to working order with the fewest allowances, tell the user in one line ("Renegade had to let one tracker script run to keep this page working"), and offer Forge.

The verifier never steps to plain `allow` for something that draws a visible ad while `allow + hide` passes.

**Loop guard.** Automatic reloads are capped. A site that fails differently on each reload stops being retried and gets a "needs attention" mark.

**User override.** The Shield panel always has: pause Shield for this page, pause for this site, report a broken page (stores the ledger and probes locally so a recipe can be forged; nothing is uploaded).

As built (M2 slice 10, D30): the page agent runs the probes in the top frame two and eight seconds after the page has loaded, where Shield is on, and takes the mildest step itself, without a reload:

- **Main document** becomes "content Shield hid": an element Shield hid that holds most of the page's own text (at least 1,500 characters and 40% of it, scripts and styles not counted) is not an ad, and is shown again (a filter list's stylesheet rule is taken out of the agent's sheets; a heuristic, a procedural rule or a recipe's hide is undone).
- **Wall text**: a fixed or absolute element over at least half the page whose text has a phrase of the `shield-core` pack's `walls.json` (anti-adblock walls, ten languages) is hidden and the page let scroll; never a login or subscription gate, and nothing on a page whose content is restricted ([Access controls](#access-controls), D179).
- **Scroll lock**: `html` or `body` that cannot scroll on a page taller than the window, with nothing fixed over its middle, scrolls again.
- **Script errors**: `X is not defined` errors are collected from the start; the app looks among the page's refused scripts for one whose stand-in (named after the address it replaces, `google-analytics.com/inpage_linkid.js`) defines `X`, answers with it, and the agent runs it in the page through the engine (`block → redirect`, no reload).
- **Site probes**: the site's recipes' probes (`min-text`, `absent`, `present`) are run, and those that fail reported.

What the agent fixed and the stand-ins the app found go to the ledger (`verifier: …`) and into the site's `verifier` recipe (`#@#` exceptions for the rules it took back, stand-in `$redirect` rules, `hide` and `unlock-scroll` steps), so the next visit starts fixed; the user sees it in Settings › Shield › Site fixes as "the verifier's", and can switch it off or delete it. **The trial** of Shield's automatic recipes (layer 3's refusals) is judged on the site's next page rather than by reloading the page the user is on: if that page lost a third of its visible text against the page the recipe was made on, or a recipe's probe failed, the recipe is taken back and the page reloaded past the cache. **The loop guard**: the verifier reloads a page by itself twice at most; then the ledger says "needs attention". As built after slice 10 (M2):

- **The main document's error probe**: the agent reports the HTTP status its page's document came back with. When that is an error (400 or more) and Shield had taken parameters off the document's address (the tab remembers that change across the redirect the engine makes for it), the app loads the address as asked, keeps it so for the rest of the run (`Shield::keep_address`) and for good (the site's `verifier` recipe gets the page's place in `asked`: its address up to the query, with any query, D38), counts the load against the loop guard, and says so in the ledger of the page that loads (`verifier: the page came back with an error (404) without the parameters Shield took off: loaded as asked, from now on (verifier:news.example:1)`). The ladder is the recipe's: switched off or deleted in Settings › Shield › Site fixes. The recipe is kept on the error, before the page loaded as asked is seen to pass; if that page errs too, it only leaves the parameters on one place of the site. A page that errs with its address unchanged is not Shield's to fix; a redirect tracker Shield skipped is not stepped back (its destination would answer the same); a network error shows Chromium's own error page, where no agent runs.
- **Probes after later changes**: once a few hundred elements have come in since the last look (an app's next view, an endless feed, a wall that comes late), the agent looks again: at least two seconds after the change and five after its last look, at most ten times a page, with the same mild steps. These looks never reload: an automatic recipe's trial is judged on a page's first look only.
- A stand-in runs once in a page, however often the app names it.

Not built: the main document's low-text probe against a site's baseline (no baseline is kept), the overlay probe without wall phrases, embedded challenges and stalled media, the "fewest allowances" fallback with its one-line notice, and a site's "needs attention" mark kept beyond the page.

## Access controls

**Shield, the verifier, recipes, Forge and Reforge never show content the user is not authorised to see** (D179). An anti-adblock wall is a request to allow ads, and may be refused: hidden, its trigger stepped down. A login or subscription gate is an access control, and is never hidden, removed or worked around, whatever else it says. Content counts as restricted when:

- the page says so: schema.org `isAccessibleForFree` false in its JSON-LD, on the page or a part of it (`hasPart`), or in its microdata. The JSON-LD is read as text, so JSON a parser would refuse still counts;
- an overlay over it is a gate: it holds a password field or one of the `gates` phrases of the `shield-core` pack's `walls.json` (ten languages: "sign in to continue", "subscribers only", "nur für Abonnenten"…);
- the server did not send it in clear: nothing in Renegade fetches, decodes or assembles text the page does not show. The recipe step that filled a container from the page's structured data (`reveal-json`, JSON-LD `articleBody`) is gone.

As built (`renegade_recipes::restricted`, `agent.js`'s `restricted` and `gate`):

- **Reforge** rebuilds no restricted page: `extract`, the one function every rebuild goes through (a kept extractor, the model's, a link followed out of a rebuilt page), refuses it; the app ends the run before any model is asked: "This page is for subscribers or signed-in users. Renegade doesn't rebuild it or write fixes for it."
- **Forge** writes no fix from a restricted page (the same words), and its instructions to the model forbid working around a login or subscription gate.
- **The verifier** on a restricted page hides no wall and unlocks no scroll; on any page it takes no overlay with a gate's words or a password field for an anti-adblock wall.
- **Recipe steps** do not run on a restricted page, and `remove` and `hide` never take a gate, on any page. Cosmetic filters (the lists', and a recipe's) still hide ads there.

Limits: a gate with none of the pack's words, no password field and no schema.org mark is not recognised; a site-wide cosmetic filter a recipe carries applies on every page of its site. The `gates` phrases grow with the pack.

## YouTube

YouTube changes its ad delivery often, so everything specific to it lives in the `sites` pack and can be replaced the same day. The mechanisms are generic; the pack aims them.

| Defence | Mechanism |
|---|---|
| Ad and measurement endpoints | Layer 1 rules |
| Ad slots in API responses | Native response rewriting: the pack lists the endpoints (player, next, browse, search) and the JSON paths to prune (ad placements, ad slots, player ads, promoted items, upsell dialogs) |
| Ad data inlined in the watch page HTML | HTML filtering on the document, with `json-prune` and `set-constant` scriptlets as a second line |
| Promoted items in home, search and sidebar feeds | Pruned from responses; cosmetic rules for anything already rendered |
| An ad that plays anyway | **Player guard**, a content agent watching the player's ad state: mute, jump to the end of the ad, press skip when it appears, restore the volume |
| "Ad blockers are not allowed" dialog | Removed by rule; playback resumed. Native rewriting leaves less for the detection to see than an extension does |
| Ads stitched into the video stream server-side | Player guard reads the player's ad markers and seeks past the segment. Crowdsourced timestamps if the community starts publishing them. This is the hardest case and the pack must be ready to change fast |

**SponsorBlock.** In-video sponsor reads are not ads by any network definition, so they are skipped with crowdsourced segments:

- Query by hash prefix (the first characters of the SHA-256 of the video id), so the service never learns which video is being watched.
- Categories: sponsor, self-promotion, interaction reminder, intro, outro, preview, off-topic music, filler. Default: skip sponsor and self-promotion automatically; the others are shown and one click to skip.
- Segments are drawn on the progress bar. A toast says what was skipped, with an undo.
- Credit SponsorBlock in the UI and README. Its data is CC BY-NC-SA, usable because Renegade is non-commercial ([D32](../DECISIONS.md)).

As built (M2 slice 12, [D40](../DECISIONS.md)): the `shield-core` pack's `sponsorblock.json` names the endpoint (`sponsor.ajay.app`), the sites whose videos it knows (`youtube.com`, `youtube-nocookie.com`), where an address carries the video's id (`?v=`, `/embed/`, `/live/`), the player's parts (the player, its video, its ad state, its progress bar) and the eight categories, each with its label, its colour and whether it is skipped by default; it is checked as it loads (the endpoint only `https://` to a named host, exactly as written, colours `#rrggbb`, plain names), as pack data comes from the network: it travels with `shield-core` through the packs channel, and a new version applies at once (the user's choice is kept apart, in Shield). Where the frame's site is one of those and Shield runs, the answer to `start` gives the page agent that part of the pack; the agent finds the video's id in the address (also after YouTube changes video in the page), and asks the app for its segments. The app takes only an 11-character id, hashes it, and asks SponsorBlock for the first four hex characters (`renegade_shield::sponsorblock::PREFIX`, not the pack's to say) with the pack's categories, through `Engine::fetch` (no cookies, no referrer; ARCHITECTURE §12). SponsorBlock answers with every video it knows in that prefix (some hundred); the app picks the video's own `skip` segments out of it, in the pack's categories. Answers are kept in memory for an hour (SponsorBlock's 404, when it knows no video in the prefix, too; a failed lookup for five minutes), at most 64 prefixes, at most two lookups at once, never on disk. Until the answer is in, the agent is told to wait and asks again every half second (an engine message to the frame would save the round trips). The agent draws the segments on the progress bar in their colours (not while an ad plays), skips a segment of a skipped category as playback enters it, with a note over the player ("Skipped: Sponsor · Undo · SponsorBlock") for six seconds, and shows a segment of another category with a Skip button while it plays; the note is in a closed shadow root. The way back (rule 7): Undo, or seeking into a segment (a click on its mark), plays it, and it is not skipped again until playback leaves it; each skip is a line of the page's ledger in the Shield panel ("SponsorBlock: skipped Sponsor, 1:06 to 1:44"), counted with what Shield changed, and a skip undone leaves it again; Settings › Shield › Sponsor segments in videos chooses skip (sponsor reads and self-promotion skipped, the rest marked), mark only (nothing skipped by itself) or off (nothing looked up), from a video page's next load, as does pausing Shield on the site. Credit: the note, Settings (with the licence) and the README. Checked against a hand-made answer (`tests/fixtures/sponsorblock/`), the agent against a page that imitates a player (`tests/agent/sponsorblock.html`), and live on YouTube. Not built: segments that mute (`mute`), the whole-video labels (`full`) and highlights (`poi`), chapters, per-category choices, submitting or voting.

The same player-guard and response-rewriting mechanisms serve other video sites through their own pack entries.

As built (M2 slice 11, D31): the `sites` pack's `youtube.json`, a pack recipe for `youtube.com` installed at start (Settings › Shield › Site fixes lists it as built in; it can be switched off, not deleted). Its filters refuse the ad and measurement endpoints (`/api/stats/ads`, `/pagead/`, `/ptracking`, `/get_midroll_`, the ad-break player call, Google's ad servers and the IMA SDK) on YouTube's pages, hide the promoted items and ad slots of feeds, search and the watch page, the ad-blocker dialog (`ytd-enforcement-message-view-model`) and the "Experiencing interruptions?" toast (D117: its fresh wrapper under `snackbar-container`, and the older `yt-notification-action-renderer`, by their text, so no other toast; English only until the pack names other languages), and add `set-constant` and `json-prune` scriptlets as a second line. Its `prune` takes `adPlacements`, `playerAds`, `adSlots` and `adBreakHeartbeatParams` out of the player answers, and the ad slots and promoted items out of the next, browse, search and shorts answers wherever a feed nests them (the `**` step), and out of the watch, home and results pages' inline `ytInitialPlayerResponse` and `ytInitialData` (the body filter prunes the JSON a document assigns inline, losslessly). Its `guard` names the player (`.html5-video-player`), its ad state (`.ad-showing`), the video, the skip buttons and the dialog: the page agent's player guard mutes an ad and runs it to its end, presses skip when it shows, gives the sound back after, and plays a video the dialog paused once the dialog is hidden. Checked against recorded fixtures (`tests/fixtures/youtube/`: player, next, browse, search and shorts answers, a watch page) and the guard against a page that imitates a player (`tests/agent/guard.html`). Not built: ads stitched into the stream (the guard sees them only where the player marks them). SponsorBlock: above.

## Sponsored content and suggestions

Anything labelled sponsored is hidden, wherever it appears.

- **Search results pages:** rules for the major engines remove ad blocks, shopping carousels and "sponsored" results.
- **Shops and marketplaces:** sponsored product tiles are removed from listings.
- **Feeds:** promoted posts are pruned from responses where the API marks them, hidden by rule otherwise.
- **The address bar:** Renegade owns it. It never shows sponsored suggestions, trending promotions or shopping results. Suggestions fetched from a search engine are filtered to plain query completions. See [tabs-and-omnibox.md](tabs-and-omnibox.md).
- **New tab page:** no sponsored tiles, no news feed.

As built (M2 slice 13): the filter lists already hide the search engines' own ad blocks (Google, Bing, DuckDuckGo, Yahoo) and promoted posts (Reddit); what they leave on purpose, a shop's own sponsored listings, is the `shield-core` pack's `sponsored.txt`: cosmetic rules in the filter syntax (with `amazon.*` for every country's shop), compiled into an engine of their own and joined with the lists' for every frame, so a recipe's `#@#` (the verifier's, when a rule took a page's content) takes one off, and a pause takes them all. Kept narrow: Amazon's sponsored search results and product-page carousels, Google's shopping units, Bing's ad results, DuckDuckGo's and Yahoo's ad blocks. The suggestion filter (`renegade_shield::sponsored::plain_completions`) cuts a search engine's suggestions down to plain query completions: entries described or flagged with one of the search pack's `suggestionMarkers` (sponsored, trending, shopping, in eight languages), entries of a kind the engine marks as other than a query (`google:suggesttype`), and addresses are left out. The search pack says how each engine answers (`suggest`: OpenSearch or phrases). The address bar fetches no suggestions yet (M4, off by default): the filter is built and tested on recorded answers (`tests/fixtures/suggest/`), not wired. Not built: promoted posts in feeds beyond the lists' rules, other shops.

## Tracking protection

"Do not track" is a request. This is enforcement.

| Threat | Defence |
|---|---|
| Analytics and tag managers | Blocked at layer 1; replaced by stand-ins that define the expected functions so sites do not break |
| Tracking pixels and beacons | Blocked by rule; plus a heuristic for 1×1 images and `sendBeacon` calls to third parties |
| Link decoration (`utm_*`, `fbclid`, `gclid` and the rest) | Stripped at navigation and from copied links, using `$removeparam` rules |
| Redirect trackers (`out.example/?url=…`) | Unwrapped: Renegade goes straight to the destination |
| Bounce tracking | Sites that only ever redirect get their storage cleared |
| Third-party cookies | Blocked. Always. Done with the engine's cookie filter (may this cookie be sent, may it be stored), not by editing headers |
| Cross-site storage and cache probing | Chromium's storage and network-state partitioning, kept on |
| CNAME-cloaked trackers | Uncloaked at layer 1 |
| Referrer leakage | Cross-site referrers trimmed to the origin |
| Hyperlink auditing (`ping`) | Disabled |
| Ad-tech browser APIs (Topics, Protected Audience, Attribution Reporting) | Disabled |
| Fingerprinting | The identity layer: [personas.md](personas.md) |
| WebRTC address leaks | Local addresses hidden; only the default public route is used |
| The browser's own reporting | Disabled; see [ARCHITECTURE §12](../ARCHITECTURE.md#12-what-renegade-itself-sends-over-the-network) |

Renegade also sends `Sec-GPC: 1` and `DNT: 1` and exposes `navigator.globalPrivacyControl`. They are the weakest tools here; they are sent because in some jurisdictions the first one is a legally binding opt-out.

As built (M2), checked on a page of our own and two real sites (S2, "Found in M2"):

- **Link decoration**: Shield sends a request (pages and frames included) to its address without the parameters the lists' `$removeparam` rules name (135 click ids in uBlock's privacy list on every site, and rules for named sites) and those of the `shield-core` pack's `params.txt` (the `utm_*` campaign tags and a few share tags, which the lists leave on purpose). The engine redirects the request there before it leaves, so the address bar shows the clean address. `adblock` matches a parameter by its exact name only. "Copy link address" copies the cleaned link too.
- **Redirect trackers**: a page or frame Renegade loads from an address in the `shield-core` pack's `unwrap.json` (Google's `/url`, Facebook's and Instagram's link shims, Reddit's `out.`, YouTube's `/redirect`, and others) goes straight to the destination it carries, which must be an `http` or `https` address; the tracker is never contacted.
- **Referrers**: Chromium's default policy already sends only the origin to other sites. Where a page's policy would send its whole address to another site (`unsafe-url`, `no-referrer-when-downgrade`), Shield cuts it to the origin. Within a site the policy rules.
- **Third-party cookies**: blocked by Chromium's own setting (`profile.cookie_controls_mode`), which also keeps them from scripts in third-party frames (the Storage Access API's prompt is the frame's way to ask). A request Shield changes gets its cookies from CEF, which ignores that setting, so for those Shield decides: none to or from another site than the page's. The way back: where Shield is paused, a request to another site gets its cookies (through the same mechanism); a script inside such a frame still cannot read them, the Storage Access API is its way.
- **Beacons**: `navigator.sendBeacon` to another site is blocked (a heuristic, in the ledger as a block). `<a ping>` sends nothing (Chromium's `enable_a_ping`, off).
- **GPC and DNT**: `Sec-GPC: 1` with every page and frame (not with subresources: ponytail, the header matters at navigation), `navigator.globalPrivacyControl` from the page agent (not in workers), `DNT: 1` and `navigator.doNotTrack` from Chromium's own setting. GPC goes where Shield is paused too: it is an opt-out, not a block.
- **Ad-tech APIs**: Protected Audience and Attribution Reporting are switched off as Chromium features (`joinAdInterestGroup` and `attributionSrc` are gone); their preferences are ignored by the engine. The Topics API is gone from Chromium 156.
- **WebRTC**: Chromium's own policy, which hides a host's addresses behind mDNS names. Using only the default route is not built: the policy that does it gives no candidate without a STUN server (two peers on one machine or network cannot connect, rule 8), and the one between drops the mDNS names and shows the addresses (D26).
- **Tracking pixels** (the 1×1 image heuristic): what a pixel is shows only in its answer, so the heuristic learns. Shield measures each image a page asks for from another site with a query (a pixel reports through its parameters; a spacer has none): the engine reports its type and size once it is complete (`Rewrite::measure`, `EngineEvent::Loaded`). One that came back as at most 100 bytes of image (a 1×1 GIF is 35 to 43) is a tracking pixel: its address, query aside, is refused on the page's site from the next load (`||px.example/p.gif^$image,domain=news.example`), as Shield's automatic recipe, on trial like attribution's; the ledger says `tracking pixel <address>: refused from the next load`. Most pixels never get that far: the filter lists name them. The ladder is the automatic recipe's: the verifier's trial, the recipe switched off or deleted in Settings, Shield paused. A one-coloured icon can be as small as a pixel; refusing it leaves a few blank pixels.
- **Bounce tracking**: Renegade's own, per persona (personas.md, "Bounce tracking"; D49), since Chromium's mitigation (DIPS, also called BTM) records no bounce here (S8, "Found in M2: bounce tracking"). A site a tab passes through unused has its cookies and storage cleared after an hour; the page landed on says so in its ledger.
- Not built yet: uncloaking trackers no list names (D33; the lists block some 35,600 known ones, and M12's own build brings the alias chain).

## Cookie Monster

Cookie banners are answered automatically with **reject everything except what is strictly necessary**. No AI involved.

In order, until one works:

1. **Known consent platforms.** `autoconsent` rules (and Consent-O-Matic rules as a second source) detect the platform and drive its own opt-out path: reject all, or open preferences, untick everything, save.
2. **Pre-answer.** For platforms that store the choice in a known cookie or storage key, write the "rejected" value before the page's scripts run, so the banner never appears.
3. **Generic.** Find the banner (a fixed or sticky element with consent vocabulary, from the `consent` pack's keyword tables), then: click the control that means reject / decline / necessary only; failing that, open settings, switch every toggle off, confirm.
4. **Hide.** If there is no way to refuse, hide the banner and unlock the page. Hiding gives no consent, and the trackers the banner was asking about are blocked regardless.

Rules:

- **Never click accept.** The single exception: the user turns on "accept on this site" because a site refuses to work otherwise.
- The verifier confirms the banner is gone and the page scrolls.
- The address bar shows a small cookie icon for a moment: "Refused 214 partners". The total goes in the Shield panel.

As built (M2, D27): the page agent loads DuckDuckGo's autoconsent (the `consent` pack: its runtime and its rules for 1,483 consent platforms and sites, 18.1.0, MPL-2.0) in every page's top frame, and in a frame inside a page only when the frame's address matches a frame rule's pattern or one in the pack's `consent.json` (Sourcepoint's privacy managers). The engine runs it, so a page's content security policy does not stop it (checked: a page that forbids `eval` and inline script). It costs a page 1 to 4 ms to load and up to 7 ms to pick the rules for the address, measured.

1. **Known consent platforms**: autoconsent's rules, which it runs in the page's own world (its eval snippets are called, not evaluated). It hides a known platform's banner from the start (its prehide), drives the opt-out path, and runs the platform's own test after a refusal where it has one. Consent-O-Matic's rules are not a second source yet.
2. **Pre-answer**: not built. Writing a platform's "rejected" value before its scripts run needs each platform's cookie format, which nothing checked yet; autoconsent's prehide keeps the known banners from showing meanwhile.
3. **Generic**: autoconsent's heuristics, in the mode that only clicks a button that says reject (never its modes that click "OK" or the only "Accept"). Opening the settings to switch every toggle off is done only by platform rules.
4. **Hide**: autoconsent's cosmetic rules hide what cannot be refused. When autoconsent found no platform within five seconds, or its opt-out failed, the agent's last resort looks for a fixed or sticky element along the bottom, top or middle of the window whose text has one of the pack's words (`cookie`, `consent`, `Einwilligung`… never "privacy", which a page's own header uses), with a button, under 3,000 characters, inside a component's open shadow root too; it hides it (in the ledger as `consent: cookie banner hidden`) and lets the page scroll again.

The ledger: each frame's outcome (`refused`, `checked`, `hidden`, `failed`) with the platform's name or `generic`; the Shield panel shows it in one line ("Cookie banner refused and checked (Sourcepoint)"), and a report keeps it. The ladder is `refuse → hide → allow`: pausing Shield on the page or the site turns Cookie Monster off there, and the banner is the user's to answer. Not built: "accept on this site", the address bar's cookie icon and its count of partners, the verifier's own check (autoconsent's test stands in for it). Not handled: consent or pay, a refusal answered with a wall that asks for consent or a subscription (7 of the acceptance run's 30 pages; O21, the owner's).

## What the user sees

- A **Shield button** in the address bar with a count. Its panel lists what was done on this page, grouped: ads, trackers, cookies, sponsored, compromises. Each compromise explains itself in one sentence. As built: the count is the requests that never left (blocked, or answered with a stand-in) plus the elements hidden, and a click opens the panel in the sidebar (the tab's own window covers anything drawn over the page, D16). The panel lists the requests by host (a stand-in marked as such) and the hidden elements by rule; grouping by kind comes with cookies, sponsored content and the verifier's compromises. The button is not shown on Renegade's own pages.
- Toggles: pause for this page, pause for this site. Either loads the page again under the new choice. A site's pause is saved; a page's lasts until Renegade closes (the page is its address without the fragment).
- **Report this page**, in the panel, opens a form in the sidebar: "An ad got through" or "The page is broken", and a note. Saving writes `<profile>/reports/<time>-<site>/`: `report.json` (the page's address and title, the note, the lists that were on, whether Shield was paused on the site or the page, every request the page made with what Shield did with it, and the elements hidden, by rule) and `page.html` (the page's live DOM, as the engine serializes it). Nothing is uploaded. The `fixture` tool turns a report into a test fixture ([tests/fixtures/README.md](../../tests/fixtures/README.md), D23).
- When ads get through: the Forge offer. When a site cannot be cleaned: the Reforge offer.
- A lifetime counter in Settings.

## Data

| Table | Columns |
|---|---|
| `shield_site` | site, paused, accept_cookies, forge_consent, baseline_text_len, last_checked (so far: site, paused) |
| `shield_stats` | day, site, ads, trackers, cookies, sponsored |
| Recipes | see [recipes.md](recipes.md) |

Page reports are files, not rows: `<profile>/reports/`, one folder per report, kept until the user deletes them.

The per-page ledger is held in memory for open tabs and dropped on close, except for an entry the user reports. It starts again when a tab's main frame commits a new document (not on a same-page navigation). So far each page keeps its request log: every request the page and its workers made, in order, with layer 1's verdict, the first 2,000 of a page (the counts go on); the blocked ones are the ledger, and a report keeps them all. And each frame's last word on what layer 2 hid: elements, by rule. The engine reports requests in batches, at most ten times a second, so a page that retries a request in a loop does not flood the app. The page's own request comes before its document commits, so it is not in its log.

The site the Shield button pauses is the page's registrable domain (`news.example.co.uk` → `example.co.uk`). The user's list choices are the setting `shield.lists`.

## Acceptance

M2:

- With default lists, the fixture set of 30 recorded ad-heavy pages renders with no ad elements visible and no verifier probe failing.
- A fixture page that breaks when its analytics script is blocked is fixed automatically by a `redirect`, with no reload, and the fix is stored.
- A fixture anti-adblock wall is removed, or its trigger is stepped down the ladder, and the article is readable.
- A fixture page that re-inserts a removed ad every second stops doing so after layer 3 attributes and disarms the script.
- Recorded YouTube watch-page and API fixtures come out with no ad placements; the player-guard fixture skips a forced ad.
- SponsorBlock: only a hash prefix leaves the machine; a known segment is skipped.
- Cookie fixtures for the ten most common consent platforms end with a "rejected" state and no banner.
- A tracking-decorated URL is navigated and copied without its tracking parameters.
- `shield` tests run with no network and no CEF.

M6:

- Forge produces a passing recipe on the AI fixture sites within three rounds, and a second visit loads it without calling the model.
- A changed fixture (fingerprint drift) triggers the re-ask.
- Reforge renders a fixture article with title, body and images, and "Show original" returns to the page.
- A page whose content is restricted (schema.org `isAccessibleForFree` false) is never rebuilt and Forge writes no fix from it; no model is asked (D179: `a_page_whose_content_is_restricted_is_never_rebuilt`, `a_restricted_page_is_never_rebuilt_or_fixed`). On such a page no recipe step runs and the verifier hides no gate (`tests/agent/restricted.html`).
- An upkeep run repairs a deliberately broken recipe and respects the spend cap.

> Where it stands (D148): `upkeep_checks_each_sites_fix_in_a_hidden_view_once_a_day_when_on_and_away` (off by default, away only, once a day, one at a time, the timeout, the site's persona, the drifted page read for the re-ask) and `a_drifted_ai_fix_is_asked_again_without_a_click_when_switched_on` (the repair, tried on the site's next page); the cap is the queue's: the re-ask's jobs are background jobs, which it stops at the cap. Not seen in the running app.
