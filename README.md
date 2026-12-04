<div align="center">

<img src="ui/logo.svg" width="112" alt="Renegade logo">

# Renegade

**Go Renegade. Block the ads. Block the trackers. Refuse the cookie banners. No mercy.**

A web browser that takes your side. A Rust shell around a Chromium core, for Windows today; an Android app is in progress, and macOS and Linux follow.

[![Download](https://img.shields.io/github/v/release/Circuit-Biscuit/renegade?label=download&color=e8590c)](https://github.com/Circuit-Biscuit/renegade/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20·%2011%20x64-444)](#download-and-install)
[![Status](https://img.shields.io/badge/status-early%20release-orange)](#feature-status)
[![Licence](https://img.shields.io/badge/licence-AGPL--3.0--or--later-2ea44f)](LICENSE)

[Website](https://circuit-biscuit.github.io/renegade/) · [Download](#download-and-install) · [What it does](#what-it-does) · [Privacy](#privacy) · [Status](#feature-status) · [Build](#build-from-source) · [Docs](#documentation) · [Changelog](CHANGELOG.md)

</div>

---

> **Early release.** Renegade is young: v0.1.0 is its first public build, for Windows 10 and 11 (x64). Most of what is described below works today; the [Feature status](#feature-status) table says exactly what does and what does not. Expect rough edges, and please [report them](https://github.com/Circuit-Biscuit/renegade/issues).

## What it does

### Ads don't get far here

Renegade blocks ads with the best filter lists and more, then **checks that the page still works**. If blocking something breaks a site, it tries a gentler way of blocking the same thing, and every block can be undone. It is built to keep pages working, though no blocker catches everything. Logins and subscriptions are left alone: nothing in Renegade hides, rebuilds or works around a login or subscription gate ([D179](docs/DECISIONS.md)).

| Layer | What happens |
|---|---|
| **1. Network** | Requests to ad and tracking servers are refused before a connection opens: EasyList, EasyPrivacy, uBlock Origin's filters, Peter Lowe's list and host lists, kept up to date from their publishers |
| **2. Page** | Ad markup that still arrived is removed, and the holes it leaves are closed |
| **3. Script** | Code that puts ads back or refreshes them is disarmed, with uBlock Origin's scriptlets |
| **4. Forge** | With AI on: the AI studies a site and writes a fix for it, kept only if the page stays whole |
| **5. Reforge** | With AI on: a page that cannot be cleaned is rebuilt without the ads, keeping the content (never a page for subscribers or signed-in users) |
| **6. Upkeep** | With AI on: a fix that stops working is noticed and can be written again |

- **YouTube:** ad slots are cut out of YouTube's responses before the page sees them, and an ad that plays anyway is skipped. Sponsor reads inside videos are skipped with [SponsorBlock](https://sponsor.ajay.app).
- **Sponsored results:** sponsored search results and sponsored products in the shops the packs know are hidden. The address bar suggests nothing paid for.
- **No ads of our own:** Renegade shows no house ads.

### Cookie banners answer themselves

The banners Renegade recognises get the same answer, automatically and without AI: **reject everything except what the site needs to work.** Renegade never clicks "Accept"; a banner it does not recognise may still need your click.

### Nobody follows you

- Known analytics, tag managers and tracking pixels are blocked and replaced with harmless stand-ins, so sites keep working.
- Known tracking codes are stripped from links, and known redirect trackers are skipped.
- Third-party cookies are refused. Global Privacy Control is on.
- Renegade has no telemetry; the connections it does make are listed in [Privacy](#privacy).

### Every site gets a made-up you

When a site's scripts ask about you or your device, Renegade answers with fiction. Your name is a character from a game or a film; you live in Mordor, or Gotham. Your graphics card, canvas and audio look slightly different to every site.

- The fake is consistent, so sites do not break, and different for each site, which makes it much harder for them to compare notes.
- One switch tells a site the truth, for the times you want it (benchmarks, "can my PC run this").
- 3D and GPU content runs at full speed: Renegade changes what your hardware is *called*, not what it can do.

### One tab, one account

Three GitHub accounts, each in its own tab, all open at once. Same for Google, YouTube channels, anything.

- Each tab belongs to a **persona**: its own logins and its own made-up identity.
- A new tab continues as whoever you were in the last tab.
- Switch a tab to another account from the address bar in one click, or open a **burner** tab that leaves nothing on disk.

### Tabs that look after themselves

- **An address bar that knows where you go.** Results are ranked by your habits, not by which page happens to contain the word you typed.
- **Tabs in trails,** down the side or along the top, grouped by what you were doing.
- **Closing never loses anything.** Closed tabs go to a searchable shelf; a closed window is kept whole; Ctrl+Shift+T brings back whatever closed last.
- **Old tabs put themselves away,** to sleep and then to the shelf.
- **Spaces:** named sets of tabs (work, home, a project), each with a symbol, a colour and, if you want, an identity its new tabs use. One click or Alt+1…9 switches the window; the other spaces wait without loading.
- **Sessions and triage:** save a trail, a group or the whole window under a name; with many tabs open, Renegade proposes clean-ups you accept with one click.

### And more

- **Passwords and saved info:** a built-in encrypted vault saves and fills logins, knows which account belongs to which persona, and imports from other browsers and password managers.
- **One-click Scrub:** clears the current site's cache and storage and reloads, without developer tools.
- **Local AI, optional:** use a local model (Ollama, LM Studio…) or an API key from a major provider, for site fixes, tab triage and searching your history by meaning. Switch it off and everything else still works.
- **Import** tabs, bookmarks, history, sign-ins and passwords from Chrome, Edge, Brave, Vivaldi, Chromium or Firefox.
- **Free alternatives:** on the sites of certain paid creative and office tools, Renegade mentions that a free alternative exists, in support of the *Make internet free again* movement started by ArtCraft. You can always continue to the site.
- **The whole modern web:** a full Chromium engine with the GPU on: WebGPU, WebGL, WebAssembly, WebRTC, WebCodecs. Nothing Renegade does for privacy removes a web feature.

### Chrome extensions

Renegade runs standard Chrome extensions (Manifest V3), from the Chrome Web Store, a `.crx` file or an unpacked folder. Their buttons, badges, popups, options pages and right-click entries show in Renegade's own interface. Shield goes first: an extension can block more, never let through what Shield blocks.

#### Compatibility

What has actually been checked. Everything else is untested: it may work, since this is Chromium's own extension system, but nobody has looked yet.

| Extension | Checked | Result |
|---|---|---|
| uBlock Origin Lite | Engine spike S5: the store package's signatures, its store id, its network rules | ✅ works in every persona. Renegade already blocks ads, and running both can break sites |
| Renegade's test extensions (`tests/fixtures/extensions/`) | Automated tests and live runs: install from a folder and a `.crx`, service worker, content script, popup, storage per persona, badges, network rules against Shield | ✅ |

Known limits, for any extension: optional permissions asked at run time and the host-access choice ("on click / on this site / on all sites") are not built; a button click does not give the `activeTab` grant; features that draw Chrome's own UI (side panel, notifications) show nothing. Extensions do not run in burner tabs.

## Download and install

Get the latest version from the **[Releases page](https://github.com/Circuit-Biscuit/renegade/releases)**. Renegade runs on **Windows 10 and 11, x64** only for now.

**The installer** (`renegade-<version>-windows-x64-setup.exe`, one window: Agree and install, Options for the folder and a desktop shortcut) installs for your Windows account only, with no administrator rights, into `%LOCALAPPDATA%\Programs\Renegade`, and adds a Start menu entry. Uninstall it from Windows' installed apps; your profile stays.

**Windows will warn you.** The installer is signed with a self-signed certificate, not one Windows knows yet, so SmartScreen says *"Windows protected your PC"* and names an unknown publisher. Click **More info**, then **Run anyway**. The portable copy's `renegade.exe` may ask the same the first time. The certificate's public half is in this repository: [`packaging/signing/renegade-selfsigned.cer`](packaging/signing/renegade-selfsigned.cer).

**The portable zip** (`renegade-<version>-windows-x64-portable.zip`) needs no installation: unpack it anywhere and run `renegade.exe`. It keeps its profile in a `profile` folder beside it and changes nothing in Windows, so it cannot be the default browser.

**Make it your default browser:** in the installed copy, open **Settings › General › Default browser**, which opens Windows' Default apps page; choose Renegade there. Links from other apps then open as tabs in the running window.

**New versions:** from 0.1.1 on, an installed Renegade updates itself from this repository's releases (Settings › Updates; Off there stops it). 0.1.0 does not: download 0.1.1's installer once and run it over the old one: your tabs, settings and logins are kept. Ad and tracker lists, cookie-banner rules and site fixes do update by themselves.

Your data lives in `%LOCALAPPDATA%\Renegade\profile` (or the portable copy's `profile` folder). Logs stay in its `logs` folder; Renegade does not send them anywhere.

## Privacy

**Renegade has no telemetry.** No analytics, no crash reports, no usage statistics, no install counter. The background traffic to Google that Chromium makes by itself is switched off, as far as an idle capture shows.

**AI is optional, and local first.** It is off until you set it up: on a model on your computer, or with a cloud provider you add. If you add a cloud provider (OpenAI, Anthropic and others), page content goes to that provider only after you agree, once for each kind of data, and never from a burner tab.

Every connection Renegade itself makes is listed, with its off switch, in [ARCHITECTURE §12](docs/ARCHITECTURE.md#12-what-renegade-itself-sends-over-the-network). By default these are: the filter lists, from their publishers; Renegade's data packs, from [its packs repository](https://github.com/Circuit-Biscuit/renegade-packs) on GitHub; Renegade's own updates, from this repository's GitHub releases, once a day; and SponsorBlock, asked about the first four characters of a fingerprint of a YouTube video's id, which hundreds of videos share. Everything else (search suggestions, the breach check, the AI and its model downloads, the on-device translator's language files, extension updates) happens only once you switch it on or use it. [`tests/platform/idle-capture.ps1`](tests/platform/README.md) shows what an idle Renegade sends, on your own machine.

## Feature status

| Area | Status |
|---|---|
| Plan, architecture and specifications | ✅ |
| Engine spikes: window, network control, personas, injection, extensions, shell UI, media, site data ([findings](docs/spikes/)) | ✅ |
| Browser basics: windows, tabs, navigation, settings | 🚧 shell UI v0 (tab list, address bar, back, forward, reload, new tab, close); no title bar of its own: the tab strip or the toolbar is one, with the window's buttons, as in Edge; several windows (Ctrl+N or the New window button, and a tab dragged out of the window or moved from its menu goes to a new window or another one without reloading); tabs and every window come back after a close or a crash, each where it was, on its own monitor (whole on another one if that monitor is gone), with its own tab layout (on top or down the side, switched per window) and sidebar width (drag its edge); settings; a first run of four skippable screens (welcome, AI, search engine, import from another browser); a new tab page of cards (Shield's counts today and in all, the identities, recent and frequent pages, closed tabs and saved sessions, import); import from another browser in its own Settings section; downloads on a page of their own (Ctrl+J or the toolbar's button with its progress ring): the last 90 days by day, searchable, with progress, pause, resume, retry, open, show in folder and clear; find, zoom, context menu, full screen and printing; mouse gestures as in Vivaldi (right button held, strokes up, down, left and right; a trail and the action's name while drawing; rocker and wheel options), each one's action and new ones drawn in Settings › Gestures; the site card (the lock beside the address): persona, Shield, data, fixes and logins for the site in one place; Shield, the persona switcher, the site card and Scrub's options open as small popups under their buttons; keyboard reach, screen reader labels and contrast checked in both themes; a light theme or following Windows' (Settings › General); your own stylesheet for Renegade's pages (`user.css` in the profile, `--safe-mode` to start without it); runs inside Chromium's sandbox with the GPU on |
| No phoning home: the engine's own traffic off, local logs only | ✅ checked with an idle capture ([how](tests/platform/README.md)); certificate revocation data comes in a data pack, not from Google |
| Ad blocking, layers 1–3, with page-health verification | 🚧 layer 1: requests to ad and tracker servers are refused, with EasyList, EasyPrivacy, the uBlock filters and Peter Lowe's list, downloaded from their publishers and kept up to date; layer 2: ad elements the lists name are hidden in the page, inside web components too (open shadow roots), the generic ones before it is drawn, with the lists' procedural rules for particular sites, ad-like elements no list names yet (ad-size frames, ad labels in 17 languages, links through ad click servers), hidden ad frames stopped from loading and the gaps hidden ads leave closed; the Shield button counts both, and its panel lists them, pauses Shield on the page or the site, and reports the page; lists are switched one by one in Settings; a report keeps what happened on a page, on your computer, so it can be fixed; scripts a page expects are answered with harmless stand-ins; CAPTCHAs, payment forms and sign-in buttons are never blocked; StevenBlack's host list is on, for the phone and app telemetry the filter lists leave alone, and OISD and HaGeZi can be switched on; a list whose publisher is down comes from a mirror, and Settings shows when each was updated. layer 3: uBlock Origin's scriptlets run in pages before their own scripts, as the lists say (YouTube's ad fields pruned, anti-adblock checks defused); the lists' rules that take inline ad scripts out of a site's pages apply before the page is read; a site fix can take fields out of a site's API answers; a script from another site that keeps putting back an ad is found and refused from the next visit (a site fix of Shield's own, which can be switched off); the Shield panel lists all of it. page-health checks: once a page settles, Renegade checks it still works and fixes what blocking broke, without a reload where it can (content hidden by mistake shown again, an anti-adblock wall hidden, a locked page let scroll, a refused analytics script the page needed answered with a harmless stand-in), keeps the fix for the site's next visit, and takes back Shield's own automatic fixes that break a page; it checks again when the page changes a lot later on, and a page that breaks without the tracking parameters Shield took off its address is loaded as asked, then and from the next visit on. Trackers hidden behind a site's own names are refused where the lists name them (some 35,600 in EasyPrivacy). Not yet: unmasking the ones no list names, IP lists, ads inside web components that close their shadow roots |
| Site fixes (recipes) | 🚧 a fix for one site, imported in Settings › Shield: rules for its requests and elements, and steps on its pages (remove an overlay, unlock scrolling, restore cut-off text from the page's own data, press a button); each is checked before it is kept and can do nothing outside its site; it can be switched off, rolled back or deleted, and the Shield panel lists what its steps did. Not yet: response headers, forgetting storage |
| YouTube ad removal · SponsorBlock | 🚧 YouTube: ad placements, ad slots and promoted items taken out of the player's and the feeds' answers and out of the pages' own data before the page reads them, ad and measurement servers refused, promoted items and the ad-blocker dialog hidden, and an ad that plays anyway muted, run to its end and skipped (a built-in site fix, which can be switched off). SponsorBlock: sponsor reads and self-promotion inside videos are skipped, with a note and Undo, and the other segments its community marks (intros, outros, reminders to subscribe…) are drawn on the progress bar with a button to skip; Renegade sends SponsorBlock only the first four characters of a fingerprint of the video's id, which hundreds of videos share, so it does not learn what you watch; Settings › Shield marks them only or turns it off; the Shield panel lists what was skipped. Not yet: ads stitched into the video stream |
| Tracking protection · sponsored-content hiding | 🚧 tracking codes are stripped from the addresses you open and the links you copy (`utm_*`, `fbclid`, `gclid` and about 150 more), redirect trackers are skipped, third-party cookies are refused, other sites get only the address of the site you came from, never the page, beacons to other sites are blocked and `ping` links send nothing; a tracking pixel the lists miss is found by what it sends back and refused on that site from the next visit; Global Privacy Control and Do Not Track are on; the ad auction and ad measurement APIs are off. sponsored results on search pages and sponsored products in shops (Amazon, in every country) are hidden. A site a link sends you through on its way somewhere else, which you never use, has its cookies and storage in that persona cleared an hour later. Not yet: promoted posts in feeds beyond the lists' rules |
| Automatic cookie-banner rejection | 🚧 cookie banners are refused, never accepted: through the consent platform's own way to refuse (DuckDuckGo's autoconsent rules, for some 1,500 platforms and sites), by a banner's own "reject" button, or, where there is no way to refuse, by hiding the banner and letting the page scroll; the Shield panel says what happened. Not yet: answering before the banner even loads, "accept on this site", and sites that answer a refusal with a wall asking for consent or a subscription (these stay unusable for now) |
| Personas: an account per tab | 🚧 each tab belongs to a persona, whose cookies and storage no other persona sees, and keeps it across restarts; new tabs and links opened from a tab continue as the same persona; a thin stripe in each persona's colour shows which tab is whose. The account chip next to the address bar shows the tab's persona, or the account it is signed in as: the login the vault saved or filled there, or where the site's page says (GitHub for now); its switcher loads the page as another persona (shift-click: in a new tab) or signs in with another account in a fresh persona, or opens it in a burner: a persona in memory that leaves nothing on disk (no cookies, no history, no saved tab) and is gone with its last tab. Each persona has a secret seed and a made-up character (a name and a home from books, films and games, in the editable `identity` pack); Settings › Personas (or the switcher's **Edit identity…**) edits each persona's character and home, with Regenerate per part, for tabs opened afterwards, and gives it an emoji or symbol, typed or picked from a built-in grid, shown before each of its tabs and on the home page (⚡ for burners). Not yet: renaming and deleting personas |
| Identity protection · truth mode | 🚧 each persona tells sites only your first language, and each site one of two common CPU core counts, picked per site and persona (the same every visit, never fewer cores than your machine has), in every frame and worker of the page. Each site also gets its own graphics card (WebGL and WebGPU names), slightly different canvas and audio read-backs (the same every visit), no list of your fonts, an ordinary battery and network, and camera and microphone names from the persona's character, in every frame and worker. **Tell this site the truth** (the identity card, from the account chip) gives one site the real machine, for one persona, remembered; speed tests and benchmarks are offered it. A page asking where you are gets Renegade's own question: the persona's home by default (a real spot standing in for it), your real location, or no. |
| Habit-ranked address bar | 🚧 history is kept, on this computer only: every page you visit, how you got there and how long it showed, grouped into the places you go (a repository, a document, a site) with how much you use each, kept 90 days by default (a week, 30 days, a year or for ever in Settings › History, where it can also be switched off), older visits deleted for good; the ranking that puts the place you use most first, learns which place you mean by what you type, and never lets a page you saw once beat one you use daily ; the address bar lists those places as you type, best first, completes the address of a place you use, and learns what your typing means from what you pick; commands in the list ("Close this tab", "Open this page in a burner tab"…; `>` lists them all); search suggestions, off by default (Settings › Search engine), plain completions only. A place used in more than one persona has a row for each, named after the account there, and opens in that persona. Shift+Delete deletes a place from the history, and a right-click on one offers "Never suggest this site" (undone in Settings › History). Bookmarks: the star next to the address bar or Ctrl+D keeps the page (not in a burner); the address bar finds bookmarks by title, address or folder; Settings › Bookmarks lists and deletes them. Settings › Bookmarks (and the first run) imports from Chrome, Edge, Brave, Vivaldi, Chromium or Firefox on this computer, every profile, or everything at once: open tabs (as saved sessions), bookmarks, history, sign-ins (into the persona you pick) and saved passwords (into the vault). Chrome and Edge's newer sign-ins and passwords are locked to those browsers: Renegade counts them and says so (export the passwords to a CSV file) |
| Tab trails · shelf · sessions · triage | 🚧 trails: a tab opened from another sits under it in the sidebar; a trail folds to one line named after the search or the place it started at (or your name for it); pinned tabs in a row at the top; tabs dragged to reorder, into another trail or onto the pinned row, and moved from a tab's menu or with keys; tabs picked with Ctrl+click and Shift+click and grouped under a name and a colour, folded (on the strip too, and kept after a restart), renamed, ungrouped; tabs muted from their menu, with a muted speaker on them; all of it back after a restart; background tabs sleep: frozen, all but the two seen last and those playing sound, in a call or recording, waking a few seconds a minute, and sites can be kept running (Settings › Background tabs). tabs along the top instead, as a horizontal strip (Settings › Tabs) that scrolls past a minimum width, keeps the showing tab in view and lists all tabs with a search field. Each tab shows its site's icon, kept from the last visit, so tabs not loaded yet have it too. Groups have twelve colours. a closed tab goes to the shelf in the sidebar (and the address bar finds it), grouped by trail, and comes back in its persona and trail. a closed window (not the last) is kept whole among the last 10 closed windows, listed in the sidebar and on the home page with its tab count, and reopens where it was with its groups and layout; Ctrl+Shift+T reopens the tab or window closed last. a tab not looked at for 3 days is dimmed, and after a week it goes to the shelf by itself (both in Settings › Tabs; pinned tabs stay). a link to a page already open in a tab offers that tab instead of a second one. split view, two tabs side by side (the address bar's "Split view" command). Shift+click a link to peek at it over the page (Esc closes, Ctrl+Enter keeps it as a tab). sign-in and payment popups open in a small window of their own, titled with their site, so they can answer their page. a trail, a group or picked tabs saved and closed as a session in one click, or the whole window saved, reopened from the sidebar with its tabs loading as you view them, in their groups. a triage sheet (from 25 tabs, or the "Triage tabs" command) proposes closing duplicates, shelving tabs a week old, grouping a place's tabs (a tab group) and saving trails left for days, each a click with an undo; with AI, it groups tabs by topic under a name the AI writes, and saved sessions get a one-line "where you left off". a tab put back from the shelf or a restored session returns to where its page was scrolled. Spaces: named sets of tabs with a symbol, a colour and an optional persona for their new tabs, one shown per window, switched from the row at the sidebar's foot (or the strip's start) or with Alt+1 to Alt+9; the others are parked with their tabs, loading only once shown; a deleted space's tabs go to the shelf; a saved session opens as a new space. Not restored: a tab's back and forward (D51) |
| Page translation | 🚧 a page in a language that is not one of yours is offered "Translate this page?" in the top bar (Not now, Never for the language, Never for the site), its language read from the page on this computer; translated in place on this computer by Bergamot (Firefox's translator; each language's model downloaded once, checked against the pack's hashes), or by your AI with Settings › Languages › Translate with AI on; text the page adds later is translated too, and Show original puts it back; your languages, the downloaded models and what is never offered in Settings › Languages; no web translation service is used. Each model downloads from Renegade's copy of Mozilla's files on GitHub |
| One-click site scrub · storage manager | 🚧 the Scrub button next to the address bar clears the site's storage and service workers in the tab's persona and reloads past the cache, keeping you signed in; its arrow offers the cookies (signs you out), the site's fixes, its history and the persona's cache, for the site or one exact origin, with the presets Dev refresh, Sign out and Forget site. Rules per site in the same panel: the preset the button runs, a preset run when the site's last tab closes, never cache, keep nothing; your own presets; a scrub for all personas at once. Ctrl+Shift+Delete runs the button. Not yet: shortcuts for other presets, "+ third parties this page used". **Settings › Sites** lists every site that keeps storage or cookies, per persona, with its size and last visit: sortable, searchable, and cleared several at once |
| Password vault and saved info | 🚧 after a sign-in that worked, Renegade offers to save the login, or to update its password, or never to ask on that site; logins are kept encrypted on this computer under a key Windows keeps for your account, each tagged with the persona it was used in. A login field lists the site's saved logins under it, the tab's persona's first, other personas' with "Open in" them; a click fills it, never into a hidden field or a frame inside the page. "Sign in as" in the top bar fills and sends the login on a page that asks for it. A site whose name is one letter off a saved one gets no logins and a warning. On a sign-up or change-password form, the list suggests a strong password, made on this computer (length and kinds of characters in Settings › Vault). Your name, e-mail, phone and address, saved in Settings › Vault, fill address and contact forms from the same list, only into the fields you can see, and nothing is sent until you send it. Settings › Vault imports the CSV exports of Chrome, Edge, Firefox, Bitwarden and 1Password, exports an encrypted file (or a CSV, behind a master password), sets a master password, and lists reused and weak passwords, and, if you turn it on, passwords known from breaches (only the first 5 characters of each password's hash are sent). Not yet: showing a saved password, a common-password list, and an outside review of the crypto before release |
| AI setup: local install, detection, API keys | 🚧 on the welcome page and in Settings › AI; used by history search by meaning (titles, addresses and what the pages say) and tab triage. While the AI works, the top bar says so and where; Settings › AI lists what was sent (no content, 7 days). With AI off, a one-line hint in the Shield pane when it could have helped, which you can switch off for good |
| AI site fixes, rebuilt pages, scheduled upkeep (layers 4–6) | 🚧 site fixes: "Let the AI fix this site" in the Shield pane writes a fix, tries it and keeps it if the page stays whole. A page that marks its content for subscribers or signed-in users is never rebuilt or fixed, and no fix hides a sign-in or subscription prompt (D179). Rebuilt pages: "Rebuild this page without the ads" in the Shield pane shows the page's text, images and links in Renegade's own layout, with nothing of the site's running; the AI writes the site's rebuild once, and later rebuilds of the site need no AI. Links in a rebuilt page open rebuilt; when the AI finds no fix, or Shield can't clean a page, the pane offers the rebuild. An embedded player (YouTube, Vimeo and the like) becomes a link to it. Reporting that an ad got through offers the AI's fix, and a fix whose rules find nothing on the page is not kept. Upkeep: when a site changes under its AI fix (seen on your own visits), the Shield pane says the fix stopped working and offers to fix it again, and Settings › Shield › Site fixes marks it. With Settings › AI › Fix sites again without asking (off by default), the AI writes the new fix by itself. Settings › AI › Check site fixes while you're away (off by default) checks each site with an AI fix once a day in a hidden page; Site fixes shows when each was last checked |
| Delta updater · data packs · releases | 🚧 data packs: Shield's data, site fixes, Cookie Monster's rules, the filter lists' index and the search engines come as signed packs, checked before they are used and set aside if they fail to load. They update from the public packs repository; a pack not there yet keeps its built-in copy. Releases: v0.1.0, a Windows installer (per user) and a portable zip; installed, Renegade can be the default browser, and links from other apps open as tabs in the running window; an installed version goes back to the one before if a new one keeps failing to start. The app's own updates (Settings › Updates): a daily check of Renegade's GitHub releases, patches to the files that changed, the new version at the next start; a fork can set its own source. From 0.1.1 on: 0.1.0 is updated by hand once |
| Chrome extensions | 🚧 Install from the Chrome Web Store (a listing's address), a `.crx` file or an unpacked folder, restart to finish; store extensions update daily, and an update that asks for more waits for your yes; extension buttons in the address bar with their badges, popups and clicks; options pages; context-menu entries; what an extension can do, in plain words, before it is installed; Add to Renegade on a store listing, and the store's own Add to Chrome asks Renegade; Shield goes first: what it blocks stays blocked whatever an extension allows. [the list above](#compatibility) says which extensions were checked |
| Free-alternative nudges | ✅ |
| macOS and Linux builds | ⬜ |
| H.264/AAC video and DRM playback | 🚧 the downloads ship our own engine build, which plays H.264, AAC and HEVC (D149; `scripts/build-engine.ps1`, `CEF_PATH`); a build from source on the stock engine plays none of them, so Vimeo, Twitch and Instagram videos do not play there. Not yet: DRM (Widevine), so most paid streaming does not play |
| Android and iOS | 🚧 Android: an app on GeckoView (`android/`): tabs, each in a persona's own cookie jar, with a persona switcher and burners that leave nothing; the vault, unlocked with the device's biometric or PIN, saving sign-ins and filling logins; an address bar ranked by the desktop's history and habit; Shield blocking ads and trackers through a built-in extension; and the packs' seed copies. Not yet: cosmetic filtering, persona identities (fingerprint answers), pack updates. iOS: the engine is chosen (WKWebView) and Shield's rules convert to WebKit's content rules; the app waits for a Mac |
| Signed / notarised installers | 🚧 the launcher and the installer carry a self-signed Authenticode signature, which the release tool checks. Not yet: a certificate Windows trusts (SmartScreen warns, see [Download and install](#download-and-install)), the app's own files signed, macOS |


✅ done · 🚧 in progress · ⬜ not yet

## Build from source

Renegade builds on Windows x64 with [rustup](https://rustup.rs) (it installs the pinned Rust version itself), the Visual Studio C++ build tools, [CMake](https://cmake.org) and [Ninja](https://ninja-build.org). Clone it to a short path such as `C:\src\renegade`: the build fails once a file's full path passes 260 characters. The first build downloads the Chromium engine (about 175 MB).

```sh
cargo run -p renegade-app -- --profile=profile    # a development build, with its profile in the checkout
```

A development build runs on stock CEF, which plays no H.264, AAC or HEVC video. [AGENTS.md](AGENTS.md#commands) lists every command: the sandboxed build that ships, our own engine build with the codecs, the installer, the Android app and the tests.

## How it's built

| Layer | Where | What |
|---|---|---|
| App | `crates/renegade-app` | Window, tabs, wiring |
| Engine boundary | `crates/renegade-engine`, `crates/renegade-engine-cef` | A small trait, and its Chromium (CEF) implementation |
| Shield | `crates/renegade-shield` | Ads, trackers, cookie banners, sponsored content, page-health verifier |
| Recipes | `crates/renegade-recipes` | Per-site fixes: built-in, automatic and AI-written |
| Personas | `crates/renegade-personas` | Separate logins and made-up identities per tab |
| Navigation | `crates/renegade-nav` | History, address-bar ranking, tabs, shelf, sessions |
| Vault | `crates/renegade-vault` | Encrypted passwords and saved info |
| AI | `crates/renegade-ai` | Model providers, local setup, hardware detection |
| Store | `crates/renegade-store` | The profile's database |
| Updater | `crates/renegade-updater`, `crates/renegade-launcher` | Signed manifests, binary patches, data packs, the release tool |
| Shell UI | `ui/` | The browser's own interface: plain HTML, CSS and JavaScript |
| Data packs | `packs/` | What Renegade knows about sites, as signed data, not code |
| Android | `android/`, `crates/renegade-ffi` | The Android app on GeckoView, and the layer that gives it the feature crates |

Rust for everything we write, on top of [CEF](https://github.com/chromiumembedded/cef) through [cef-rs](https://github.com/tauri-apps/cef-rs).

## Documentation

| Document | What it covers |
|---|---|
| [AGENTS.md](AGENTS.md) | Rules and commands for anyone, human or AI, working on the code |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Engine choice, processes, crates, request pipeline, glossary |
| [docs/DECISIONS.md](docs/DECISIONS.md) | What was decided and why; open questions |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Milestones, tasks, current status |
| [docs/specs/](docs/specs/) | One specification per feature |
| [docs/spikes/](docs/spikes/) | What the engine really does: findings of the engine spikes |
| [SECURITY.md](SECURITY.md) | Reporting vulnerabilities, key handling |

## Contributing

Bug reports and ideas are welcome in [Issues](https://github.com/Circuit-Biscuit/renegade/issues). Before you change code, read [AGENTS.md](AGENTS.md): the rules, the commands and what "done" means here. Security problems go through [SECURITY.md](SECURITY.md), not a public issue. Fixes for a specific site's ads or cookie banners usually belong in the [packs repository](https://github.com/Circuit-Biscuit/renegade-packs), not in Rust.

## Licence and credits

Renegade is free, and licensed under the [GNU Affero General Public License, version 3 or later](LICENSE) ([D24](docs/DECISIONS.md#d24-licence-agpl-30-or-later)). You may use it, change it and share it. If you share a changed copy, or run one for other people over a network, you share your source too.

© Circuit Biscuit.

Renegade stands on work by others: [Chromium](https://www.chromium.org) and [CEF](https://github.com/chromiumembedded/cef), [cef-rs](https://github.com/tauri-apps/cef-rs), Brave's [adblock-rust](https://github.com/brave/adblock-rust) with Servo's [cssparser](https://github.com/servo/rust-cssparser) and [selectors](https://github.com/servo/stylo), [EasyList](https://easylist.to), [uBlock Origin](https://github.com/gorhill/uBlock), [Peter Lowe's list](https://pgl.yoyo.org/adservers/), the [StevenBlack](https://github.com/StevenBlack/hosts), [OISD](https://oisd.nl) and [HaGeZi](https://github.com/hagezi/dns-blocklists) host lists, [AdGuard](https://github.com/AdguardTeam/AdguardFilters) filters, DuckDuckGo's [autoconsent](https://github.com/duckduckgo/autoconsent), [SponsorBlock](https://sponsor.ajay.app) (whose segments, by its contributors, are shared under [CC BY-NC-SA 4.0](https://creativecommons.org/licenses/by-nc-sa/4.0/)) and [Ollama](https://ollama.com).
