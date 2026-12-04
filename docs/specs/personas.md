# Personas: one tab, one account, one made-up identity

> Crate: `renegade-personas`. Milestone: M3.
> Engine behaviour was checked in M0 by spikes [S3](../spikes/S3-personas.md) and [S4](../spikes/S4-injection-and-overrides.md). Their limits are written into this spec.

Two requested features are one mechanism (D6):

- **Multi-account per tab.** Three GitHub accounts, each in its own tab, at the same time, with no switching.
- **Identity protection.** When a site's scripts ask about the user or the device, Renegade answers with fiction.

A **persona** is both: a sealed set of cookies and storage, plus the fictional person and device that sites see when they ask. Different personas are different people to the web.

## Part 1: the model

```
Persona
  id, label, colour, glyph
  jar            storage directory (or in-memory for a burner)
  character      who this persona claims to be: name, home, flavour
  seed           secret from which every fingerprint answer is derived
  options        proxy (later), truth-mode sites, strictness
```

- Every tab belongs to exactly one persona. Tabs of the same persona share cookies and logins, exactly like tabs in a normal browser.
- Tabs of different personas share nothing: cookies, localStorage, IndexedDB, cache, service workers and the fingerprint all differ.
- First run creates one persona. A user who never wants a second one never has to think about any of this.

**Engine mapping** (confirmed, [S3](../spikes/S3-personas.md)). One CEF `RequestContext` per persona, each with its own `cache_path`. A burner persona uses a context with an empty `cache_path`, which lives in memory; every such context is separate from every other. Three rules:

- The persona directory is `profile/engine/<id>/`, a **direct child** of the engine's root directory, and never named `Default` in any letter case: that folder is Chromium's own profile, and sharing it breaks the persona ([S3](../spikes/S3-personas.md), found in M1). A deeper path is accepted without error and then silently not used: the persona would lose its logins at every restart. Check after first use that the directory is not empty.
- A view can be created on a context only after the engine reports the context initialized (tens of milliseconds).
- Tabs of different personas share one window as Chrome style native child windows, each on its own context ([ARCHITECTURE §9](../ARCHITECTURE.md#9-shell-ui-and-the-bridge), D16).

Session-only cookies are dropped at restart, like in any browser. Each persona directory is a whole Chromium profile, about 5 MB when new.

As built (M3): a persona's id is also its directory's name: 1 to 32 lowercase letters, digits and dashes, never `default`, nor a name Windows keeps for a device (`renegade_personas::valid_id`, checked again whenever a persona is read from the store). The first persona gets the id `tabs`, the directory every tab shared before personas existed, so the logins made then carry over; the others get eight random hex digits.

## Part 2: which persona a tab gets

| How the tab was opened | Persona |
|---|---|
| New tab (button, shortcut) | The persona of the tab that was last active |
| Link opened in a new tab, `window.open`, middle click | The opener's persona |
| A page's sign-in or payment popup (`window.open` with a size, from a click; its own window, D162) | The opener's persona (its request context) |
| Link from another app, or the first tab of a new window | The persona that was last active anywhere |
| From the address bar, picking a result that remembers a persona | That persona (see [tabs-and-omnibox.md](tabs-and-omnibox.md)) |
| "Open link as ▸" in the context menu | The one chosen |
| Restored from the shelf or a session | The one it had |

The rule the owner asked for is the first row: a new tab continues as whoever you were just being.

As built (M3): the first three rows and the last, for a session restored at start; a tab put back from the shelf (M4) has the one it had, or the showing tab's if that persona is gone or was a burner. "Last active" is the showing tab's persona; at start, the persona of the tab that showed last time, for the addresses given on the command line and the welcome page. A saved tab whose persona no longer exists comes back as the first persona. Each tab's persona is saved with it (`tabs.persona`). The engine makes a persona's request context with its first tab, which waits until it is ready, as do the persona's other tabs that come meanwhile (rule 2).

## Part 3: switching accounts

The **account chip** sits at the left of the address bar: the persona's colour and glyph, and the account that persona is signed in as on this site, when known.

```
[● acme-work ▾]  github.com/acme/repo
```

Clicking it opens the switcher:

```
 On github.com
 ● acme-work         Work                ← current
 ● side-project      Freelance
 ● my-handle         Personal
 ─────────────────────────────
 ＋ Sign in with another account          (new persona, this site, signed out)
 ⚡ Open in a burner                       (forgets everything when closed)
 ─────────────────────────────
 Manage personas…
```

- Personas that already have a session on this site are listed first, by the account name, because that is what the user recognises.
- Choosing one **moves the tab**: the same URL reloads under the other persona. Shift-click opens it in a new tab instead.
- "Sign in with another account" creates a persona and reloads the site signed out. The new persona is named after the account once the user signs in.
- Each tab shows its persona's colour as a thin stripe, so a glance at the sidebar shows who is who.

As built (M3): the chip shows the persona's colour and label (the account name comes with account-name detection); its title says which character sites are told about. The switcher opened as a pane in the sidebar, like the Shield panel, not as a dropdown over the page: anything over a tab must be an owned frameless window (D16), which the address bar's list brought first (M4). Since D146 it is a popup under the chip, in such a window (experience.md, Popups). It lists every persona in the order they were made, the tab's own marked; listing those with a session on the site first comes with account-name detection, "Open in a burner" with burners, "Manage personas…" with Settings › Personas. Moving a tab loads the same address in a new, hidden view in the other jar and closes the old view; once that is gone, the new one takes its place (made first, because the engine closes the window with its last tab). A page that asks "Leave site?" and is told to stay keeps the tab where it was, and its replacement waits hidden until the window closes: nothing reports that answer. A new persona from "Sign in with another account" is named after its character until account-name detection names it after the account. The stripe is on every tab; the showing tab is marked by its background.

**Knowing the account name.** In order of reliability:

1. The username the vault filled or saved for this site in this persona.
2. An `account` hint in a pack recipe for the site: a selector or meta tag that holds the signed-in name (for example a user-login meta tag). Read locally, stored locally.
3. Otherwise the persona's own label.

Stored in `persona_site(persona_id, site, account_label, avatar_url, last_seen)`.

As built (M3): the hints are the `identity` pack's `accounts.json`, not a recipe field: for a site (a registrable domain), a regular expression with one group, matched against the page's HTML as it is once the page has loaded (the engine's `page_source`, read only on the sites the pack names; GitHub's `user-login` meta tag to begin with). Recipes are Shield's vocabulary for changing pages; this only reads. The name is kept if it is printable and at most 64 characters, with the HTML's entities decoded. A page that names no account changes nothing: it cannot tell "signed out" from "a page that does not say". The vault's username (source 1), as built in M5: when the vault saves a login after a sign-in, or fills one (from the list or "Sign in as"), its username is the account of the tab's persona on that site, and a page's hint does not replace it for the rest of the run (after a restart, the name kept is whichever came last; the next save or fill puts the vault's back). Stored as `persona_site(persona, site, account, last_seen)`; the avatar is not read. A burner's accounts are kept in memory only. The chip shows the account, the switcher lists the personas signed in on the site first, by account, and a persona made by "Sign in with another account" takes the first account it is seen signed in as for its label. Not built: the "Keep both accounts?" offer.

**Gentle automation.** If the user signs out and back in as someone else on the same site in the same persona twice, Renegade offers once: "Keep both accounts? Put the second one in its own persona." Dismissed means never asked again for that site.

**Sub-accounts inside one login** (a second YouTube channel under one Google account, an organisation switch) are server-side state within one session. Each persona simply remembers its own choice, which is what the user wanted.

## Part 4: identity protection

### Scope

Covered: everything a site can learn **by script, without asking the user**. Not covered: what the user types into a form. (The vault can offer the persona's fictional details when filling a form, as an option. It never does so silently.)

### Two kinds of lie

Random nonsense is easy to detect and makes a browser stand out. So Renegade lies in two registers (D13):

- **Plausible** for machine-read values (user agent, screen size, GPU string, canvas pixels). The answer looks like a common real device. It is derived from `HMAC(persona seed, site)`, so one persona shows one site the same device every time, and shows a different device to every other site. Sites cannot link the user across sites or across personas.
- **Fiction** for human-read values (a name, a place, a device label). Here the answer is the persona's character: a name and a home from popular culture.

### The character

Each persona draws a character from the `identity` pack: a name pool of well-known game, film and book characters, and a place pool of well-known fictional locations. Examples of the kind of thing in the pack: a starship commander from the Citadel; a caped billionaire from Gotham; a wanderer whose address is Mordor. The pools are data, so users can edit them, and nothing in the code depends on any particular entry.

Each place carries what the APIs need: a display name, a real-world stand-in coordinate for the geolocation API (a filming location or the canonical real-world equivalent), and a time zone for strict mode.

As built (M3): the pools are `packs/identity/characters.json` (`names`: `name`, `from`; `places`: `name`, `from`, `standIn`, `latitude`, `longitude`, `timeZone`), checked when read (no empty entries, coordinates on Earth, an IANA zone name). A new persona draws its name and its place from `HMAC(seed, "character")` and keeps them, so editing the pools changes only personas made afterwards. A new persona's label is its character's name until the user renames it, its glyph the label's first letter, and its colour the first of eight that no other persona has.

The user can rename a persona's label freely ("Work"). The character stays underneath as what sites are told.

**Editing the identity** (D158). Settings › Personas (in Privacy and personas; the switcher's **Edit identity…** opens the showing tab's persona there) edits a regular persona's character: its name and the work it is from, and its home: name, work, stand-in, coordinates and time zone. A burner's is not editable: it is drawn fresh each time. Each field says what sites see of it: the home's name in device labels, the coordinates through the geolocation API to a site allowed it, the time zone only in strict mode (not built); the names, works and stand-in only the user sees. **Regenerate name** and **Regenerate home** fill that part from a random draw of the pack's pools, **Regenerate all** both; nothing changes until **Save**. The app checks what is saved (`renegade_personas::check_character`): every text 1 to 100 printable characters, coordinates on Earth, an IANA zone name, and a zone whose area (`Europe/`, `America/`…) holds the coordinates, by a generous box per area, since the zone is the stand-in's. The seed is not editable, so the device each site is shown (cores, graphics card, read-back noise) stays as it was: those are pinned per site, and a site sees the same device before and after. A tab carries its persona's identity from when it was made (D41), so a saved change reaches tabs opened afterwards; open tabs keep the old one until they close. The page says both, and that sites which saw the old home or location may notice the change. No migration: the character is the persona's `character_json`.

**A symbol before its tabs** (D158). The same editor gives a regular persona an optional symbol: one emoji or symbol (`renegade_personas::valid_symbol`: one user-perceived character, no letter, digit, space, control or format character), shown at the left of each of its tabs before the site's icon, pinned tabs too, and before its name in the switcher. Every burner shows ⚡, as its name already does. Without one, the colour stripe alone says whose a tab is, as before. A tab's accessible name is its title and its persona's label. Only the user sees it; it changes at once, open tabs included. Kept in `persona.symbol` (migration 0025, empty for none); a damaged one read back is dropped, the persona kept. The field is typed into (Win + . is Windows' emoji panel) or filled by its **Pick** button (D161): a popover of about 180 emoji and symbols bundled with the app (`ui/pages/symbols.json`) in sets (Shapes, Faces, Animals, Nature, Things, Marks), the ones picked lately and those in use first under Recent, arrow keys in the grid, **No symbol** to clear; nothing is fetched. The editor's fields are one-line inputs in a grid. The home page's Identities card shows the symbol in place of the colour dot.

### What sites are told

| Signal | Answer | Register |
|---|---|---|
| User agent, client hints | Current stable Chrome on the user's OS family, the most common string. Never mentions Renegade | Plausible, same for everyone |
| Platform, CPU cores, device memory, touch points | From a small set of common buckets, picked by the seed | Plausible |
| Screen and window size, pixel ratio | Rounded to common buckets | Plausible |
| Canvas read-back | Real rendering with a tiny seeded perturbation | Plausible |
| WebGL vendor, renderer, parameters | A common GPU string for the reported platform; read-backs perturbed | Plausible |
| WebGPU adapter info | Generic vendor and architecture. Features and limits are **not** reduced | Plausible |
| Audio fingerprint | Seeded perturbation | Plausible |
| Installed fonts | The OS default set only; local font enumeration is refused | Plausible |
| Battery, network type | Constant ordinary values | Plausible |
| Languages | The user's first language only, without the long tail. Set per persona context, as a plain list without q-values (as built: CEF's `accept_language_list` for the context) | Truth, trimmed |
| Time zone | Real by default (a wrong clock breaks calendars and chats). In strict mode: the character's stand-in zone | Truth or fiction |
| Geolocation | The permission prompt (Renegade's own: the engine hands the question to us) offers **Send "Mordor"** (default) or **Send my real location** (as built: and **Don't allow**; see "As built, the location question") | Fiction |
| Camera, microphone, speaker labels | Labels in the character's flavour, after permission | Fiction |
| Bluetooth, USB, serial device names | Aliased, after permission | Fiction |
| Name, address, phone via Payment Request or similar pickers | The prompt offers the character's details or the real saved ones | Fiction offered |
| Local network addresses via WebRTC | Hidden | Blocked |
| Public IP address | **Cannot be faked by a browser.** The server sees the address the connection comes from | See below |
| MAC address | Not available to web pages at all | n/a |

**About the IP address.** Any server sees the address a connection arrives from; no setting inside a browser changes that. Renegade hides local addresses, stops WebRTC from revealing routes around a VPN, and can optionally attach decoy forwarding headers (off by default: some firewalls reject them). Real masking needs a proxy, VPN or Tor. Because each persona has its own network context, **a proxy per persona** is a natural later feature and is on the roadmap. The UI must say this plainly and never imply the IP is hidden when it is not.

### Web platform guarantee

The identity layer changes what identifiers report. It never disables WebGL, WebGPU, WASM or any other API, never lowers limits below the real ones, and adds no work to draw calls (only to read-backs and info queries). Three.js, game engines and WebGPU apps run at native speed. See [ARCHITECTURE §3](../ARCHITECTURE.md#3-web-platform-guarantee).

### Truth mode

Some sites need the real machine: "can my PC run this" checkers, benchmarks, speed tests, hardware-configured web apps.

- The identity panel has **Tell this site the truth**, with scope: hardware, location, or everything.
- It is per site and per persona, remembered until switched off.
- The `identity` pack lists sites where Renegade should *offer* truth mode on first visit. It is never turned on without the user.
- If the verifier sees a page failing in a way typical of a rejected fake device, it suggests truth mode in one line.

As built (M3, D47):

- **Where**: the identity card in the persona pane (the account chip opens it) has **Tell this site the truth** with a choice of scope, and **Make it up again**. The page then reloads past the cache. The choice is kept in `persona_truth` (a burner's in memory only) and comes back after a restart.
- **What it changes**: `location` and `everything` let the site have the real location (the location question's **Send my real location** sets it, D48); `hardware` and `everything` take identity layers 1 and 2 off the site for that persona: the real core count, canvas, audio, graphics card and devices, in every frame and worker of its pages (live: the page, a worker, a shared worker and a cross-site frame all reported the real machine, and the same made-up one as before once switched off). `location` is kept for the geolocation prompt (the next task) and changes nothing yet. The languages are the persona's context's, the same for every site (first language only), so `everything` does not bring back the long list.
- **How it reaches the page**: the site's truth tag (`HMAC(site key, "truth")`, cut to 128 bits: it names neither the persona nor the site) is added to the page state every renderer is given, where the page script reads it, and to a list the engine's overrides function reads in the browser process.
- **The offer**: the identity pack's `truth.json` lists sites that check the machine (speed tests, benchmarks, WebGL and WebGPU reports). On those, while truth mode is off, the account chip's border takes the persona's colour and the card asks "Tell it the truth?". Nothing is switched on without the user.
- **Not built**: the verifier's suggestion.

### How it is implemented

Checked in spike [S4](../spikes/S4-injection-and-overrides.md). Two mechanisms, cheapest first:

1. **Engine overrides** through the DevTools protocol's `Emulation` domain: client-hint metadata, locale, time zone, geolocation, CPU count, screen size. These are applied inside the engine, so scripts cannot detect a patched function. They stop at process boundaries: every cross-site iframe and every worker is a separate target and must be sent the overrides again, while it is held paused at start.
2. **A document-start script in the main world** for the rest: canvas, WebGL and WebGPU getters, audio, fonts, battery, media device labels. In frames it is run by a hook in the renderer process as each script context is created, which was before any page script in every case tested: main frame, same-origin and cross-site iframes, `srcdoc`, and a blank iframe read in the same task that made it. It patches prototypes, keeps `toString()` results native-looking, and leaves no page-reachable handle to itself.

The script receives only the derived values for this persona and site, never the seed. Truth-mode sites get neither mechanism.

**The user agent string is not overridden per page.** The engine's own string is already the ordinary Chrome one and never mentions Renegade. Overriding it per page creates contradictions (below); if it ever has to differ from the engine's, it is set once for the whole engine.

**As built, layer 1** (M3, D45):

- **Languages**: each persona's request context is made with the user's first language only (`RequestContextSettings::accept_language_list`, from the global context's `intl.accept_languages`): `navigator.languages` and `Accept-Language` in every frame and worker, shared workers too. Setting the preference after the context is made does not reach pages; CEF's own setting does.
- **CPU cores** (`navigator.hardwareConcurrency`): per top-level site, from the persona's identity key (`HMAC(HMAC(seed, "identity"), site)`, D41) and the identity pack's `devices.json`: one of the two smallest common counts not below the machine's own, so a page never gets fewer threads than it could use (rule 8). `Emulation.setHardwareConcurrencyOverride` goes to the tab's page before each top-level navigation starts (synchronously, from `on_before_browse`), and to every cross-site frame and worker as it is held at start (D41); a frame also gets its own auto-attach, for its workers. The engine works the value out itself, with the app's function (`renegade_engine_cef::set_overrides`) and the key the tab carries (`ViewOptions::identity`), so nothing waits for the app.
- **Tabs start blank**: a tab's browser is made with no address, its DevTools session is set up, its first page gets its overrides, and only then does it load (S4). Made with its address, the first page could run before its override arrived (seen on a local page: the main frame reported the real count while its workers reported the override), and one worker started while auto-attach was being set up was held without an attach event and never ran.
- **Not overridden**: the user agent and its client hints (the brand list says Chromium, where Chrome says Google Chrome: changing it per target would contradict shared workers, which no override reaches), the screen (a common size already, on most machines; a smaller one than the window is a contradiction, S4), the time zone (real unless strict mode, not built), geolocation (with the prompts, a later task). A shared worker reports the real core count until identity layer 2 prepends its script (D41).

**As built, layer 2** (M3, D46): one script, `crates/renegade-personas/src/identity.js`, given the values of the tab's persona and top-level site (a 32-bit noise number, the graphics card the identity pack's `devices.json` gives that site, the character's home, the core count), never the seed or a key.

- **Where it runs**: in every frame of a web page from the renderer hook, before the page's scripts: `http` and `https` frames, and `about:blank`, `srcdoc`, `blob:` and `data:` ones too, whose fresh prototypes would otherwise give the real machine away (the agent and the scriptlets still run only in `http` and `https` frames). Dedicated, `blob:`, module and service workers get it from the engine's DevTools session, at a breakpoint before their first script (`Debugger.setInstrumentationBreakpoint`, then the debugger is switched off again). A shared worker's script gets it in front, from the body filter (`renegade_personas::prepend`, after a `"use strict"` directive so the worker stays as strict as it was).
- **What it answers**: canvas read-backs (`getImageData`, `toDataURL`, `toBlob`, `OffscreenCanvas.convertToBlob`) and WebGL's `readPixels` of the default drawing buffer (RGBA bytes; a framebuffer object's pixels are read back exactly, since pages compute with them: GPU picking reads an object's id from one pixel under the pointer) with the lowest bit of one colour flipped in about one opaque pixel in 32, chosen by the pixel's place on the surface: stable, the same in every context of the site, different on another site, and a pixel read, written back and read again comes back as it was; WebGL's unmasked vendor and renderer, a common card from `devices.json`, and WebGPU's `GPUAdapterInfo` the same card's generic vendor and architecture (features and limits stay real); audio samples read back from an `AudioBuffer` moved by about a millionth (-120 dB), once per channel; `queryLocalFonts` refused, as if the user had said no; the battery charging and full; the network `4g`, 50 ms, 10 Mbit/s; camera, microphone and speaker labels named after the character's home (`Mordor microphone`, `Mordor microphone 2`, `Default - Mordor microphone`), in `MediaDeviceInfo`, its `toJSON` and `MediaStreamTrack.label`; and in a shared worker, the core count. Every function it replaces says it is native (`toString`, name, length), and nothing of it is reachable from the page.
- **Secure-context features come late**: WebGPU, the battery, local fonts and media devices do not exist yet when the renderer hook runs; Chromium adds them to the context right after, and a microtask queued from the hook runs before that (CEF's eval runs microtasks at once). So the script patches them again from a mutation observer's first callback, which the page's parser triggers before its first script, and in a microtask, for a frame made while a script runs. Everything they answer comes through promises, so a page cannot read them before that. In a worker held at start they are missing too, hence the breakpoint before its first script.
- **Not built**: font enumeration by measuring text (the fonts the page may use are the machine's); WebGL parameters other than the card's names; the analyser node's frequency data; `navigator.deviceMemory` and touch points; the identity card's count of answers; truth mode (identity layer 2 has no way back for a site yet: slice 9, the ladder of rule 7). Device labels are not checked live (the engine gives no camera or microphone without a prompt, which is a later task).
- **Rule 8**: drawing is untouched; the cost is on read-backs (a pass over the pixels or samples read) and on WebGL's `getParameter`, one comparison. A worker starts about 3 to 4 ms later for the breakpoint (7 to 9 ms against 4 to 6, debug build, idle page). Programs that compute with what they read back from WebGL draw it into a framebuffer object first (GPU picking, machine-learning libraries packing numbers into pixels), and those reads are exact; only what the page drew to show is perturbed (`tests/agent/identity.html` checks both).

**As built, the location question** (M3, D48): a page's question for the location no longer shows Chrome's prompt: the engine's `PermissionHandler` takes it (geolocation alone; every other question stays Chrome's, D19) and the shell shows it in a pane while its tab is showing: **Send "Mordor"** (the persona's home), **Send my real location**, **Don't allow**. Once a page may have a location, the geolocation API answers the home's real-world stand-in (`Emulation.setGeolocationOverride`, 30 m accurate) on every site of the persona, sent with layer 1's overrides to the page and its cross-site frames; Chromium remembers the permission itself, so a site asks once. **Send my real location** turns on truth mode's `location` scope for the site (`everything` if it had `hardware`), so the identity card shows it and **Make it up again** takes it back; the page's overrides are worked out again before the answer goes, so the real location is what it gets. Checked live on three local sites: the place's stand-in, the real location, a refusal (`PERMISSION_DENIED`), and no second question on a site already answered. Camera and microphone prompts stay Chrome's (their labels are fiction already, layer 2); Bluetooth, USB and serial device names are not aliased yet.

**Workers are the weak spot.** There is no renderer hook for workers. Two routes exist and neither covers everything:

| Worker | Script before its first statement | Overrides |
|---|---|---|
| Dedicated (also from a `blob:` URL, also a module worker) | Yes, by pausing it through DevTools | All but `navigator.platform` |
| Service worker | Yes, by pausing it through DevTools | All but `navigator.platform` and `navigator.userAgent` |
| Shared worker | Only by prepending to its script file in the network layer | None: it reports the real machine |

Together the two routes reach every worker but a shared worker made from a `blob:` URL; module workers too, whose imports run after both (S4, "Found in M3"). So Renegade uses both (D41): dedicated and service workers are held at start and given the engine overrides by DevTools, and the identity script at a breakpoint before their first script (D46), shared workers get the script prepended by the body filter. Until Renegade builds its own engine, values are chosen so that a window and a worker agree where no route reaches: the platform is never changed away from the real OS family (the table above already says "the user's OS family"), and the user agent is never set per page.

**Delivering per-site values** (D41). The renderer hook gets its data when the view is created, and cannot ask the browser process at the moment a frame appears. So the renderer works the values out itself: the tab carries the persona's identity key, `HMAC(seed, "identity")`, never the seed; the app's page script finds the frame's top-level site and derives `HMAC(key, site)`. The site is the **top-level** one, the tab's page's, in every frame: a frame of another site shows the same device as the page around it, and a tracker's frame sees a different device on every site. In a cross-site iframe's own process the renderer has no main frame; the hook reads `location.ancestorOrigins` instead, whose last entry is the top page's origin. Workers get the same values from the browser process, which knows the tab's page.

When Renegade builds its own engine (M12), the script-level patches move into the engine, where they cannot be detected at all, and the worker gaps close.

### What the user sees

The **identity card**, from the account chip:

> **To github.com you are**
> *the persona's character and home*
> Chrome on Windows · 8 cores · a common integrated GPU · 1920 × 1080
> 12 questions answered with fiction on this page
> `[ Tell this site the truth ]`

It is meant to be fun to look at and easy to screenshot.

As built (M3, D47): at the top of the persona pane, for the showing page's site: the character and home, then "Chrome on Windows · N cores · the graphics card" (in truth mode: the real count and "the real graphics card"), a line on truth mode (on and its scope, the offer, or that the rest is made up), and the truth mode controls. The card is the page's identity ledger (rule 7): it says what the site is told, and truth mode is the way back. Not built: the count of questions answered with fiction (the identity script would need a channel to the app, which it does not have: it leaves nothing the page could reach), and the screen size (not overridden, D45).

## Bounce tracking

A tracker that sends a tab through its own site on the way to another (a link through `t.tracker.example/r?u=…` to a shop) gets to set its own first-party cookie there, which partitioning does not stop. Chromium's own mitigation records no bounce in Renegade (S8). Renegade's (D34, D49), per persona:

- **Passed through**: a step of a server's redirect, or a page that sends itself on (no click from the user, no address bar, back or forward) within 10 seconds of its start, with no click or key from the user on it; and neither the site the chain of such steps started from nor the one it goes on to. Within one site there is no bounce.
- **Used**: a click or a key on one of the site's pages, in its top frame (the page agent says so, `touched`). A site used within 45 days, one the persona is signed in to (its account is known), one in truth mode, or a sign-in provider (the identity pack's `signin.json`: a silent single sign-on passes through the provider when the user is already signed in there, and clearing it would sign them out everywhere), is never cleared.
- **Grace period**: one hour from the last time it was passed through. Once it is over and the site was not used since, its cookies, storage and service workers in that persona are cleared (Scrub's DevTools commands, through a tab of the persona, as it starts a navigation).
- **Ledger** (rule 7): the page the tab lands on gets a line, "bounce tracking: passed through t.tracker.example, which you never used: its cookies and storage in this persona are cleared in an hour unless you use it". The way back is using the site: one click on one of its pages before the hour is over keeps everything.
- **Data**: `bounce` (persona, site, touched, bounced, origin), migration 0016; a burner's in memory only.

Checked live (local sites): a server redirect and a page that sent itself on with `location.replace` were each noted, with the ledger line on the page landed on; pages left from the address bar within seconds were not; and with the grace period made to pass (the record's time set back), both trackers' cookies were gone.

## Burner personas

"Open in a burner" creates a persona in memory with a fresh seed and character. It is destroyed when its last tab closes. Burners are also what Renegade itself uses for background checks (Shield upkeep), so those never touch the user's sessions.

As built (M3): **+ Open in a burner** in the switcher moves the tab to a new burner (shift-click: opens the page in a new tab as one); its name in the chip and the switcher starts with ⚡. A burner's jar is a request context with no directory (S3), which the engine drops with the burner's last tab; the app forgets the persona then. Nothing of a burner reaches the disk: no persona row, no saved tab (its tabs are left out of the session, so they do not come back after a restart), no visit or title in the history. New tabs and links from a burner's tab stay in it, like any persona's. Checked live: a page signed in in a burner, closed, then Renegade closed: no new directory under `engine/`, and the page's session id in none of the profile's files. Background checks in burners come with Shield's upkeep.

## Managing personas

Settings › Personas: edit the identity (built, D158, see "The character"), rename, recolour, see which sites each is signed in to, clear one persona's data, delete, export or import a persona's storage directory, and (later) set a proxy. Deleting a persona deletes its jar; the vault entries that were used in it are kept and unlinked.

## Data

| Table | Columns |
|---|---|
| `persona` | id, label, colour, glyph, character_json, seed (encrypted with the vault key from M5; stored as it is until then), symbol (migration 0025, empty for none) |
| `persona_site` | persona_id, site, account_label, avatar_url, truth_scope, last_seen (as built: persona, site, account, last_seen; truth mode has a table of its own) |
| `bounce` | persona, site, touched, bounced, origin: bounce tracking (migration 0016) |
| `persona_truth` | persona, site, scope (`hardware`, `location` or `everything`): truth mode, a row only while it is on (migration 0013) |
| `tab` | …, persona_id (see [tabs-and-omnibox.md](tabs-and-omnibox.md)) |

Burners are never written to the database: neither the persona, nor its tabs, nor their history. `created` and `last_used` columns come with the features that need them.

## Acceptance

- Two tabs on the same fixture site under two personas hold two different logged-in sessions at once; closing and reopening the app keeps both.
- A new tab takes the persona of the last active tab; a link opened from a tab takes that tab's persona.
- Switching persona from the chip reloads the same URL under the other jar.
- The same persona shows the same fingerprint to one site across restarts, and different fingerprints to two different sites; two personas differ on the same site.
- A fingerprint test fixture reads a user agent with no "Renegade" in it, a bucketed screen size, and a generic GPU string.
- With identity protection on, a WebGL fixture and a WebGPU fixture render correctly and within a small margin of the frame time with it off. (Checked in M3 with `tests/platform/identity-perf.html`: draw calls and render passes the same, within run-to-run spread; read-backs dearer, as allowed.)
- Truth mode on a fixture returns the real values and survives a restart.
- The geolocation prompt defaults to the fictional place and returns its stand-in coordinates.
- A burner's storage is gone after its last tab closes.

### Where the acceptance stands (end of M3)

| Item | Status | Evidence |
|---|---|---|
| Two personas, two sessions on one site, kept across a restart | ✔ | Live (PR 40), and again with **three** personas on a local sign-in page (M3's exit case): each signed in as itself, all three back after closing and reopening. Found: a forced kill (not a close) lost the newest session cookie while local storage kept it, since Chromium writes cookies to disk lazily; a normal close keeps them |
| A new tab takes the last active tab's persona; a link, its tab's | ✔ | `tabs_keep_their_personas_and_new_tabs_take_the_one_last_active_or_their_openers` |
| Switching persona from the chip reloads the URL in the other jar | ✔ | `the_switcher_moves_a_tab_to_another_persona_or_opens_its_page_as_one`; live (PR 46) |
| The same fingerprint to a site across restarts; another to other sites and personas | ✔ | `a_persona_shows_a_site_the_same_device_after_a_restart_and_another_to_other_sites`; live (PR 64: three sites; PR 81: the same made-up device after a restart) |
| A fixture reads no "Renegade" in the user agent, a bucketed screen, a generic GPU | ✔ in part | No "Renegade" in `navigator.userAgent` (live, end of M3); a common GPU string from the identity pack (PR 64). The screen is **not** bucketed, by decision (D45: a screen smaller than the window is a contradiction, and most screens are a common size already) |
| WebGL and WebGPU at the same speed with identity on | ✔ | `tests/platform/identity-perf.html` (PR 106): drawing the same, read-backs dearer as rule 8 allows |
| Truth mode returns the real values and survives a restart | ✔ | Live (PR 81) |
| The geolocation prompt defaults to the place and returns its stand-in | ✔ | Live (PR 90); `a_pages_location_question_is_answered_with_the_place_the_truth_or_no` |
| A burner's storage is gone after its last tab closes | ✔ | Live (PR 51): no jar directory, its session in none of the profile's files |

