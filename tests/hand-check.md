# Hand check: the owner's test round

The one list for the owner's test round. Everything merged so far that was built and tested without being run in the running app is here, grouped by area in the order one person can walk through in one sitting. Each item says what to do and what should happen, with its D-number (docs/DECISIONS.md) or milestone. Special setup is in brackets:

- **[AI model]** needs a local model (Ollama, or another runtime the `models` pack names). Tier 2 is the target.
- **[Ollama installer]** runs Renegade's managed install: only on a machine where installing is allowed, and only after a yes.
- **[cloud key]** a provider's API key. Not part of this round unless the owner says yes: the first live cloud call is an owner decision.
- **[second display]** a second monitor, with another scale than the first.
- **[local page]** a page served from this computer (`python -m http.server 8000 --bind 127.0.0.1` in the repository root, then `http://127.0.0.1:8000/tests/...`).
- **[test site]** any real site named in the item; the owner picks it.
- **[network]** sends something off the machine on purpose. Say yes first.
- **[update source]** a local update source with a built older version.
- **[display on]** the display must be on and unlocked.

Problems found become fix pull requests (ROADMAP, Next action). Note each failure with its URL or steps, and what the page or window showed.

---

## 0. Setup and builds

- [ ] **Tests pass on this checkout.** `cargo test --workspace` and `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`. Expect all green (AGENTS.md).
- [ ] **Sandboxed release build.** `powershell -ExecutionPolicy Bypass -File scripts\build-sandboxed.ps1 -Release`. Expect `target\sandboxed\release\renegade.exe`, and it starts with a fresh `--profile=profile\platform` and shows the welcome page. This is the form that ships (AGENTS.md; tests/platform/README.md).
- [ ] **Debug build with logs.** `cargo run -p renegade-app`, and with `RENEGADE_LOG=debug` set for the engine's focus and window decisions (AGENTS.md). Use it for the checks that need `<profile>\logs\renegade.log` or `engine.log`.
- [ ] **Fresh profile.** Delete `<profile>` (or use a new `--profile=`) to see the welcome page again (section 1).
- [ ] **Ports.** Ports 47815 and 47816 may be held by leftover servers. Use 47817 or higher for test servers (m9 handoff).

## 1. First run and welcome

- [ ] **Four welcome screens.** On a fresh profile, Back and Next move between them, "n of 4" shows, Skip all leaves everything as it is, and Start browsing on the last screen ends it. Expect the welcome page never to show again (D111).
- [ ] **Bring your stuff.** On the "Bring your stuff" screen (or the import in Settings), the list shows the browsers found on this computer; import bookmarks and history from one of them. Expect them in Settings › Bookmarks and the address bar (PR 112, 113; tabs spec).
- [ ] **Import everything (D156).** Close Chrome and Edge first (a running Edge holds its open tabs and cookies). Settings › Import (or the welcome page): the list has every profile (Chrome's two, Edge's). Press **Import everything** into your first persona. Expect, per profile: open tabs as saved sessions "Tabs from …" (open one from the session list), bookmarks, history, passwords in Settings › Vault (about 80 from Chrome's first profile), and a plain line that Chrome and Edge protect their sign-ins and the newer passwords, with the export steps. Measured on this PC: every Chrome and Edge cookie is app-bound, so no sign-in comes over; sign in again. A second press adds no duplicate bookmarks or passwords (it adds the tab sessions again). The log (`<profile>/logs/renegade.log`) has counts only.
- [ ] **Search engine choice.** Pick a search engine on the welcome page and search from the address bar. Expect the chosen engine (M1, D18).
- [ ] **First-run AI screen.** Screen with AI: detection lists what runs on this computer; "Use it" with the role picker; the three-step opt-out ends in a clean state. [AI model] for the detection to find something; without one, the screen says nothing is found (D80).
- [ ] **No house-ad question.** The welcome has no house-ad question. Expect this (it waits for the owner's answer to O10, M10).

## 2. Shell and look

- [ ] **New tab page (D157).** Ctrl+T. Expect the address field and the cards: Shield (today and in all; browse a news site, open a new tab: today went up), Identities (each persona's colour and name; a click opens a new tab as it; Burner opens a burner tab; Manage opens Settings › Privacy and personas), Recent and Frequent (pages you visited; a click goes there), Restore (close a tab: it is listed, a click reopens it; a saved session reopens), and the import card while the history is short (its button opens Settings › Import), later only a link at the bottom. Typing in the page's field goes there. Restart: Shield's "in all" is kept. Light theme, and Tab through the page: every chip, link and button reachable, with a focus ring.
- [ ] **Import in Settings (D157).** Settings has an Import section; typing "import" in Settings search finds it. Expect the browsers found, Import everything first.
- [ ] **Welcome page chrome.** On a fresh profile of the installed build, the welcome page shows with the sidebar and toolbar around it (as in the debug and sandboxed builds, 2026-11-30). If it ever fills the window without them, note whether the window was in full screen (F11) and what came before.
- [ ] **Redesigned shell in dark.** Sidebar, address bar, tab list, Settings, Extensions and the other `renegade://` pages look as the design pass set them (dark anthracite, orange-to-red accent, flat). Check the mark in the sidebar and on tab tiles (D120, D121, D122, D123, D125).
- [ ] **Settings layout.** Settings has a left navigation, a search box, one-line rows. Search finds a row; a section picked in the navigation takes the keyboard to its heading (D122, D113).
- [ ] **Mark and app icon.** The R mark shows in the taskbar, the window icon and the installer (D124). On the installed build the bootstrap patch shows the icon too (`build-sandboxed.ps1`).
- [ ] **Light theme.** The theme setting in Settings (`shell.theme`), set to Light. Expect the whole shell, Settings and the pages to switch at once, without a restart; contrast readable (D114, PR 177).
- [ ] **Follow system.** Theme: Follow system. Switch Windows' app mode dark and light. ⚠ Not checked in the running app: expect the shell to follow the Windows app mode as Chrome does (D114).
- [ ] **Reforge page in light.** `renegade://reforge` stays dark by design (its page is dark only, D125). Expect it dark in both themes.
- [ ] **User stylesheet.** Settings › General › User stylesheet: Show file opens `<profile>\user.css` in Explorer; add `body { background: #fdd; }`, press Apply. Expect the change on the shell and `renegade://` pages (D118). Not yet seen: the Explorer reveal and the row.
- [ ] **Safe mode.** Start with `--safe-mode`. Expect the same `user.css` change to be ignored (D118).
- [ ] **Site card.** Click the lock before the address. Expect a popup under it (D110, D146): who you are here (identity, account), persona select, Tell the truth, Burner; Shield counts with Pause, Fix with AI, Rebuild, Details; Data with Scrub, Sign out, Presets and rules; Fixes; Login with Sign in as and Manage. Esc closes it.
- [ ] **Top-bar popups, real mouse (D146).** Open Shield, the report form, the persona switcher, the site card and Scrub's options by their buttons. Expect each under its button; a click on the page closes it; its button toggles it; Esc returns the keyboard to the button (if opened by the keyboard) or to the page (if by a click). ⚠ Not yet checked with the real mouse: the session could not make Renegade the foreground program. This is the first thing to check.
- [ ] **One pane at a time (D146).** Open a second pane while one is open: the first closes. A 400 ms guard keeps the click that closed a pane on its own button from reopening it.
- [ ] **Address-bar list, real mouse.** Click a row of the address-bar list with the real mouse. Expect the window to stay active and the caret to stay in the address bar (S6, "Not checked with the real mouse").
- [ ] **Shortcuts.** Ctrl+Shift+N opens a new tab page in a new burner (each press its own). Ctrl+Shift+Delete scrubs the showing site. Ctrl+Shift+A opens the persona switcher with the keyboard on its first persona. Ctrl+K is "find anything". Shift+click on a link peeks. Ctrl+Shift+B hides the sidebar and shows it again (M10, PRs 147 to 149; experience.md).
- [ ] **Mouse gestures (D174).** On a web page and on renegade://settings/: hold the right button and draw left: Back, with a faint orange trail and "← Back" by the pointer; no context menu after. A plain right-click (no move): the menu, as before. Up then down reloads; down then right closes the tab; down opens a new tab; up on a link opens it in a background tab, up elsewhere goes to the top; left then up reopens the closed tab; right then up and left then down switch tabs; down then up duplicates. Esc while drawing: nothing, no menu. A page with its own right-click menu (e.g. a web editor) still gets it on a plain right-click. Settings › Gestures: Sensitivity High makes short strokes count; the trail off leaves only the label; rocker on: hold right + click left goes back, hold left + click right goes forward, no click lands on the page; wheel on: right held + wheel switches tabs; Alt + left on: Alt + drag draws, Alt+click on a link still does what it did. New gesture: pick Find, Draw, draw ↓ ← on the settings page: the list shows it and it opens Find. Remove, change an action, Reset. Two monitors with different scaling: the trail follows the pointer on both. Alt+←, Alt+→, F5 and Ctrl+R still go back, forward and reload.
- [ ] **Rebind a shortcut.** Settings › Shortcuts: Change, press a new key with Ctrl or Alt; the command takes it. Reset gives the command its keys back. Ctrl+1 to 9, Esc and Ctrl+Enter stay fixed (experience.md).
- [ ] **Keyboard only.** Tab through the shell with no mouse: every icon button has a label and a visible accent focus ring. Hover-only buttons show when their row has the keyboard (D113).
- [ ] **Reduced motion.** Turn on Windows' "Show animations" off. Expect the shell's transitions to stop (D113).
- [ ] **Permission prompts.** A page asks for the camera: Chrome's own bubble appears (not yet Renegade's). The geolocation question is Renegade's pane (section 6). ⚠ Not yet checked: whether a permission prompt hides with its tab (Half-done, ROADMAP).
- [ ] **Downloads (D172).** On `renegade://test/`, download the slow file. Expect the downloads button after the zoom indicator, its ring filling; Ctrl+J or a click opens `renegade://downloads/` (a second Ctrl+J switches to that tab). The row shows a bar, speed and time left; Pause stops it, Resume continues the same file, Cancel then Retry downloads it again. A finished row: Open, Show in folder (Explorer with the file selected), Copy link (paste it), × removes the row and keeps the file. Delete a downloaded file in Explorer, come back to the page: it says Deleted. Find by name and by site; rows are under Today. Restart: the list is still there. A burner's download is listed as burner and gone once the burner's last tab closes. Clear… › Everything empties the list, the files stay.
- [ ] **Contrast.** `python scripts/contrast.py` after any colour change: every pair passes in both themes (AGENTS.md).

- [ ] **Nudge card (D152).** Open a product page the `nudges` pack lists (e.g. a Microsoft 365 Word page). Expect: a centred card offering the free ArtCraft app; Take me there opens it in the same tab, Continue or Esc closes it; it asks once a run; "Don't ask again" and Settings › Nudges silence it.

## 3. Tabs

- [ ] **Drag in the sidebar.** Drag a tab onto another tab, above or below it, and onto a group's line. Expect it to move there with its children (D135). Pointer capture: the drag works with the pointer outside the sidebar.
- [ ] **Drag in the strip.** With Settings › Tabs › strip on, drag a tab along the top row. Expect the same results (D135, PR 174).
- [ ] **Tab menu.** Right-click a tab: Move up and down, Move out of trail, and the rest of the menu. Keys: Ctrl+Shift+PgUp/PgDn, Alt+Shift+→/← (D135).
- [ ] **Multi-select.** Ctrl+click and Shift+click several tabs. The selection shows; the menu offers Group and Save as session (D136, D137).
- [ ] **Manual groups.** Select tabs, Group: a named group with a colour shows as a trail (fold, rename, colour from twelve). Ungroup returns them. Drop on a group line joins it. Check fold and the group menu (not hand-checked yet, tab-groups handoff).
- [ ] **Groups come back.** Restart with groups open: the groups come back with their names and colours. Burners' tabs are never saved (D136).
- [ ] **Save a selection as a session.** Select tabs, "Save as session and close". Expect the session in the sidebar, the tabs closed, and resuming it brings the tabs back with their trail names and groups (D137, migration 0022).
- [ ] **Save a group as a session.** Same from a group's menu (D137).
- [ ] **Save the window.** "Save all tabs as session" (single-tab menu, or the address bar command): the window's tabs as one session, pinned tabs included, the window stays open (D137).
- [ ] **Shelf scroll (D147).** Scroll a long page halfway, close the tab, reopen it from the shelf. Expect it back where it was scrolled. Then do the same for a session restored after a restart (D147).
- [ ] **Closed tab back in its trail.** Close a tab, bring it back: it returns to its trail with its persona and scroll position (tabs spec, row 296). Not its back and forward (D51, a known limit).
- [ ] **Stale tabs (D42, tabs spec row 297).** Leave a tab untouched past the thresholds in tabs-and-omnibox.md. Expect it dimmed, then shelved; a pinned tab is kept. Sleeping (frozen background tabs, D42) is engine-side: check that a background page with audio is not frozen. [test site]
- [ ] **Forced kill (tabs spec row 298).** Kill the app with `taskkill /F /IM renegade.exe`, start it again. Expect the window and its tabs back as they were.
- [ ] **Split view.** Address bar command "Split view with the last tab": both pages show, a click makes one the showing tab, closing one ends the split (M4). ⚠ A tab hidden after the split ends may still report `visibilityState` "visible" (S6, given to M1): check it does not play or load hidden.
- [ ] **Sign in with Google in a popup (D162).** In a persona signed in to Google, Figma's "Continue with Google" (and any "Sign in with Google" button): a small window titled `accounts.google.com — …` opens over Renegade, the sign-in finishes, the window closes and the site is signed in, with no "Unable to get profile information". Its close button closes it; closing Renegade's window closes it too.
- [ ] **Peek.** Shift+click a link: it opens over the tab. Esc closes; Ctrl+Enter keeps it as a tab (D52).
- [ ] **Duplicate detection.** Open a link to an address already open in the same persona: "Switch to it / Open another / Never mind" (PR 86).
- [ ] **Tab strip.** Settings › Tabs › strip on/off (`tabs.strip`, off by default): the row above the address bar, the sidebar only while a pane is open (PR 78).
- [ ] **Strip with many tabs (D159).** Strip on, 50 tabs or more. Expect each tab at least an icon and a few letters; the wheel and the ‹ › arrows scroll the row (dimmed at the ends); Ctrl+Tab through the tabs keeps the showing one in view; pinned tabs stay icons at the left; ⌄ opens All tabs in the sidebar: type a word, Enter shows the first found, Esc closes. Close shows on the showing tab and under the pointer; the persona's colour is a line along the top of each tab.
- [ ] **Site icons (D159).** Tabs show their sites' icons (YouTube, Figma, GitHub). Restart: the restored tabs, not loaded yet, show them too; resume a saved session and import tabs from Edge: the same. A burner's tab shows its icon but nothing of it is kept (no `favicon` row for that host if it was never visited outside a burner). Forget site (Scrub) takes the site's icon.
- [ ] **Group colours (D159).** A group's menu offers twelve colours in two rows; each looks distinct in both themes; an old group (orange, coral, red, grey, light) keeps its colour.
- [ ] **Groups fold on the strip (D164).** Tabs along the top, two groups. Click a group's chip: its tabs go and the chip reads "name · N tabs"; click again: they come back. Tab to the chip's caret and press Enter: the same. Fold a group, restart: it is still folded (also with tabs down the side). Show a tab of a folded group (Ctrl+Tab): that tab shows beside the chip, the others stay folded.
- [ ] **Tight strip tabs, symbol on hover (D164).** Tabs along the top, 40 tabs or more in two personas with symbols. Expect no gap before each tab's icon and most of its width for the title; the persona's symbol only under the pointer, in the icon's place; the coloured line on top on every tab; the tooltip names the persona. Tabs down the side: the symbol still shows before the icon.
- [ ] **Mute tab (D164).** Play a YouTube video, right-click its tab: Mute tab. The sound stops and a muted speaker shows on the tab (strip and sidebar); click it: the sound is back. Pick two tabs (Ctrl+click), their menu: Mute tabs. Move a muted tab to another persona: it stays muted.
- [ ] **Triage × (D159).** With 25 tabs or more, the Triage card's × closes it and it stays closed; three tabs of a new site in different trails bring it back; the "Triage tabs" command shows it any time.
- [ ] **Address-bar list, history and retention.** Type a place you visited: the best row, inline completion, arrow keys, Enter. Shift+Delete removes a place; "Never suggest this site" stops it (PR 73). Settings › History: keep for a week, 30 days, 90 days (the default), a year or for ever (PR 52).
- [ ] **Commands in the list.** Type a word of three letters or more: the command rows appear; typing `>` starts a command (PR 66).
- [ ] **Search suggestions.** Settings › Search engine: turn suggestions on. Expect suggestions below the rows, at most three; no sponsored suggestion (PR 66, M2 slice 28).
- [ ] **Bookmarks.** The star or Ctrl+D bookmarks the page; again deletes it. Bookmarks open in the showing tab, belong to no persona (PR 112).
- [ ] **Find anything.** Ctrl+K finds a tab, a site or a command (PR 107).

## 4. Windows

- [ ] **New window.** Ctrl+N opens a window 32 DIP below and right of the first, with a new tab in the showing tab's persona; maximized if the first is (D141).
- [ ] **New window button (D160).** The sidebar's foot has New window under New tab; with tabs along the top, an icon after New tab. Expect the same as Ctrl+N.
- [ ] **No title bar, vertical tabs (D160).** Tabs down the side: no empty row above the sidebar; the top bar ends with minimize, maximize and close. Drag the top bar's empty space (and the brand row) to move the window; double-click it to maximize and again to restore (the middle button's icon follows); right-click it for the window menu; Alt+Space opens the same menu. Close on a second window shelves its tabs; on the last it quits.
- [ ] **No title bar, tabs along the top (D160).** Settings › Tabs along the top: the strip ends with the three buttons; its empty space after the tabs drags the window and double-clicks to maximize. Dragging a tab still drags the tab, not the window. With the strip hidden (Ctrl+Shift+B), the buttons move to the top bar.
- [ ] **Frame, snap and resize (D160).** Resize from all four edges and corners, also where the page meets the edge (a 4 DIP frame around the page while not maximized). Drag the window to the top edge (maximizes) and to a side (snaps); Win+arrows; Win+Z for snap layouts. ⚠ Hovering maximize does not show the snap layouts (not built). Taskbar and Alt+Tab show "Renegade" with the mark. Light theme: the buttons readable; close turns red on hover.
- [ ] **Move tab to new window.** Tab menu: "Move tab to new window". The moved tab keeps its page, persona and back list; it leaves its trail (D141, D142).
- [ ] **Move tab to window.** Tab menu: "Move tab to window ›", pick another window by its showing tab's title (D142).
- [ ] **Each window its own.** Tabs, trails, pins, split and peek, the list and full screen belong to their window. Full screen in one window does not change another (D141).
- [ ] **Close a second window.** It is kept whole, not shelved (D167): the sidebar's Closed windows section (and the home page's Restore card) lists it with its tab count. The last window closes with its last tab.
- [ ] **Reopen closed windows (D167).** With three windows, give the second a group and tabs on top, put it on the other monitor, then close it, then the third, then a tab. Ctrl+Shift+T three times: the tab, then the third window, then the second, back on its monitor with its group and layout. Click a closed window in the sidebar: it opens where it was. A page with "Leave site?" in a second window: Cancel, then use the window; it is not listed.
- [ ] **The session survives every close (D163).** With a few tabs open, close the window by its × button, then restart; then by Alt+F4, by the taskbar's "Close window", with the window minimized, and with two windows by the taskbar's "Close all windows". Each restart opens every tab again. Close the last tab by hand: the next start brings it back. `<profile>\backups` holds the last 3 copies of `renegade.db`.
- [ ] **Spaces (D171).** First start on this build: the sidebar's foot has a shelf button, one lit 🏠 Main and +; your tabs are all there. + makes "Work" (pick a symbol, a colour, a persona): the window shows one new tab, as that persona; Ctrl+T opens as it too. Click Main: its tabs, groups, pins and showing tab come back, only the showing tab loading. Alt+1 and Alt+2 switch; Settings › Shortcuts lists Space 1 to 9. Right-click a space: Edit, Move, Delete (its tabs land on the shelf under the space's name). Tabs on top: the row starts the strip, smaller. Ctrl+N: the new window shows an empty or new space; its row shows the first window's space with a dashed ring, and clicking it brings that window forward. Close the second window, Ctrl+Shift+T: it comes back with its space. Restart, and kill Renegade during a switch: every space keeps its tabs. A saved session's + opens it as a new space. Turkish or German keyboard: AltGr+digit still types # $ { [.
- [ ] **Restart with two windows.** The session keeps every window with its bounds (D141, migration 0023).
- [ ] **Sidebar width (D165).** Drag the sidebar's right edge: it follows between 180 and 480 DIP, the page beside it resizes. Double-click the edge: back to the default. Tab to the edge, ←/→ change it. Restart: each window has its own width again.
- [ ] **Tabs on top or left, per window (D165).** In one of two windows, the button by New window (Tabs on top): only that window changes; again (Tabs on the left): back. Settings › Tabs › "Default for new windows" changes no open window; Ctrl+N then opens with it. Restart: each window comes back with its own layout.
- [ ] **Two monitors (D165).** [second display] One window on each monitor, one of them maximized; also one maximized onto the second monitor with Win+Shift+→. Quit and start: each window is back on its monitor, the maximized ones maximized there. Quit, unplug (or disable) the second monitor, start: its windows come back whole on the primary. Change the second monitor's scale (100 % ↔ 150 %) between two starts: its windows come back inside it.
- [ ] **Drag a tab out to empty desktop.** Drag a tab out of the sidebar or strip and let go outside the window: a new window opens there, the size of the one the tab left (D143).
- [ ] **Drag a tab onto another window.** Let go over another window's area: the tab joins it at the end of its tabs (D143). Checked once in the running app (S9, "Found in slice 3").
- [ ] **Drop on a second display.** [second display] Drag onto a display with another scale than the first. ⚠ Not tried (S9): expect the tab to land where the pointer is, at its place.
- [ ] **Drop with a covered window.** [display on] Drop a tab on a point where another program covers the other Renegade window. ⚠ Not tried (S9): expect the drop to go to the window on top, or to a new window if none is visible.
- [ ] **Owned popups in each window.** The address-bar list, the persona switcher and an extension's popup open over the right window (S9, "Owned windows of ours"). ⚠ Not tried: changing an owned window's owner.
- [ ] **Taskbar restore.** Minimize a Renegade window with several tabs; restore it from the taskbar. Expect the tabs to draw and take input (S6; restoring from the taskbar was not checked, the script used `ShowWindow`).
- [ ] **Split view across windows.** Not tried (S9): move one split tab to another window and check both show.

## 5. Shield and the verifier

- [ ] **An ad-heavy news page.** [test site] Open a recorded page from `tests/fixtures/README.md` that passed (for example a public news site from the 15 that pass). Expect no visible ad, the page readable, the Shield count in the button (M2, shield.md).
- [ ] **The 15 known failures.** The pages that failed in M2's acceptance (consent or pay walls, shop sponsored placements, empty ad space; `tests/fixtures/README.md`). Expect the same failures and nothing new or worse.
- [ ] **Cookie banners refused, never accepted.** [test site] On the ten consent platforms (OneTrust, Cookiebot, Didomi, Sourcepoint, InMobi Choice, TrustArc, Usercentrics, Complianz, CookieYes, iubenda): the banner is refused or hidden; no accept click happens (D27). Known misses: iubenda's newer banner on iubenda.com and TrustArc's newer dialog on trustarc.com.
- [ ] **Sponsored results on search pages.** [test site] Search on Google, Bing, DuckDuckGo and Amazon: the sponsored results and carousels are gone; the organic results stay (M2, shield-core `sponsored.txt`).
- [ ] **YouTube, ads.** [test site] Play a video with pre-roll or mid-roll ads: no ad plays; the player keeps going; a forced ad is skipped by the player guard (D31).
- [ ] **YouTube, the dialog.** [test site] A "Experiencing interruptions?" style ad-blocker dialog does not appear (D117, PR 150).
- [ ] **SponsorBlock.** [test site] On a YouTube video with known segments: a sponsor segment is skipped with a note and an Undo; the progress bar has marks; seeking into a segment plays it; "Skip" offer for the rest. Settings › Shield: skip, mark only, off each do what they say (D40).
- [ ] **SponsorBlock network.** [network] Chromium's net log shows `/api/skipSegments/` with four hex characters only (D40).
- [ ] **Verifier stand-in, real page.** [test site] A page that needs a blocked analytics script: the verifier gives it the stand-in with no reload, and the fix is kept. Passes on our own page; not yet on a recorded real page (M2, verifier).
- [ ] **Anti-adblock wall, real page.** [test site] A site with an anti-adblock wall: the wall is removed and the article readable. Passes on our own page; not yet on a real page (M2).
- [ ] **Ad put back every second, real page.** [test site] A site whose script re-inserts an ad every second: it stops after attribution (D29). Passes on our own page (`reinsert.html`); not yet on a real page.
- [ ] **Reddit video (D176).** [test site] On your own profile, after updating: the log says `auto:reddit.com:… refused the site's own script: taken out` once, Settings › Shield › Site fixes no longer lists `redditstatic.com`, and a Reddit post's video plays with sound. Browse Reddit a while: no new `auto:reddit.com` fix names `redditstatic.com`.
- [ ] **Shield pause on a site.** Pause from the Shield button: the site's ads come back; resume and they go. A cross-site frame's scriptlets obey the pause too (D46).
- [ ] **Report this page.** Panel: Report this page, "An ad got through", a note, Save. Expect `<profile>\reports\<time>-<site>\report.json` written (shield.md). Check the report holds no page content beyond what it says.
- [ ] **Panel.** The panel lists the requests that never left, by host; the elements hidden, by rule; the Shield button counts both (PR 17).
- [ ] **Copied link is clean (PR 21).** A link with `utm_*` in it: copy it from the context menu, paste it somewhere: the copy has no tracking parameter. DevTools cannot drive the context menu, so this is the only check.
- [ ] **Global Privacy Control.** [local page] `navigator.globalPrivacyControl` is `true`, and the request carries `Sec-GPC: 1` (M2, tracking protection).
- [ ] **Site fixes.** Settings › Shield › Site fixes: import a recipe, switch it on and off, roll back, delete, show the JSON (M2 slice 8).
- [ ] **Lists.** Settings › Shield lists: each list has a switch, its host, when it was updated, why it failed, and Update now. Host lists: StevenBlack on by default; OISD and HaGeZi off (M2, PR 16).
- [ ] **Packs.** Settings › Shield › Packs: each pack with its version. "Update now" asks the public packs repository (D168): each pack the repository has comes back up to date, with no error; a pack it has no folder for yet shows a 404 error and keeps its built-in copy.
- [ ] **Access controls stay (D179).** [local page] `tests/agent/restricted.html` passes (no recipe step runs on a page marked not free; the gate stays). On a news site whose article is for subscribers: Rebuild without ads and Let the AI fix this site both end with "This page is for subscribers or signed-in users…", and its sign-in or subscription prompt stays.

## 6. Personas, identity and storage

- [ ] **Two personas, one site.** [local page] Sign in as two different accounts on one local sign-in page in two personas, side by side. Each is signed in as itself (PR 40).
- [ ] **Three personas, restart.** [local page] Three personas signed in on one local page: close and reopen. All three back, each as itself (M3 exit).
- [ ] **Forced kill, personas.** [local page] Sign in, then `taskkill /F` the app and restart. Expect the local storage session back; the newest session cookie may be lost (a finding of M3: Chromium writes cookies lazily). A normal close keeps it. Write down what came back.
- [ ] **Switcher.** Move a tab to another persona from the chip: the same address reloads in the other persona's jar. Shift-click "Open in" opens the page as that persona in a new tab. "Sign in with another account" makes a persona and moves the tab to it, signed out (PR 46).
- [ ] **Stripe and chip.** Each persona's colour stripe on its tabs and its chip in the address bar; the chip names the account (PR 46, PR 53).
- [ ] **Account name.** [test site] Sign in to GitHub (your own account): the chip shows the account name; the switcher lists the personas signed in there first (PR 53, the `identity` pack's `accounts.json`).
- [ ] **Burner.** "+ Open in a burner": the name starts with ⚡; no new jar directory appears in the profile. Close its last tab: the burner's session is in none of the profile's files (PR 51).
- [ ] **Identity stability.** [local page] A fingerprint page (`tests/agent/identity.html`, or a canvas test) on one site: the same device after a restart; another site shows another device; another persona shows another (D41, D47).
- [ ] **Identity, cross-site frame and workers.** [local page] Page, blank frame, cross-site frame and its worker agree within a site and differ between sites (D46).
- [ ] **Truth mode.** Identity card: Tell the truth on a site. The page reports the real GPU and cores, also in workers; still after a restart; switch it off: the made-up device returns, as before (D47).
- [ ] **Edit identity (D158).** Persona switcher › **Edit identity…**: Settings opens on Privacy and personas with that persona's editor open (not shown for a burner tab). Each field has a line on what sites see. **Regenerate home** changes only the home fields, **Regenerate all** all of them; nothing is kept until **Save**. Save a time zone that does not fit the coordinates (`Europe/London` with a New Zealand latitude and longitude): refused, naming the time zone. Save a good edit: the switcher's identity card shows the new name and home at once; a new tab's camera names (or the location question's "Send …") use the new home; an already open tab keeps the old one until closed. Restart: the edit is kept.
- [ ] **Symbol picker and compact editor (D161).** Settings › Privacy and personas › Personas: every field is one line high, in a grid; nothing is a tall box. **Pick** opens a grid under it: Shapes, Faces, Animals, Nature, Things, Marks (Recent first once something was picked or a persona has a symbol). Arrow keys move in the grid, Enter picks, Esc closes and the focus is back in the field; a click picks and closes. **No symbol** clears it. Win + . in the field still types any emoji. Save: the tabs show it. The home page's Identities card shows the symbol in place of the dot.
- [ ] **Imported sessions kept once (D161).** With the owner's profile (which has "Tabs from Google Chrome (…)" three or four times): start, and the home page's Restore card lists each once. Settings › Import › import open tabs from the same browser again: no new copy. A saved session's × on the home page deletes it. A one-tab session reads "1 tab", on the home page and in the sidebar.
- [ ] **Persona symbol (D158).** In a persona's editor set the symbol to 🦊 and save: every tab of that persona shows 🦊 left of its icon at once, pinned tabs too, and the switcher shows it before the persona's name. A burner's tabs show ⚡. Clear the symbol: only the colour stripe again. Try `ab` or two emoji: refused. A screen reader reads a tab as its title and the persona's name. Restart: kept.
- [ ] **Identity card.** The card at the top of the persona pane shows the character, home, browser, cores, graphics card and the truth controls (D47).
- [ ] **Geolocation question.** [local page] A page calls `navigator.geolocation`: Renegade's pane asks: "Send Mordor" (default), "Send my real location", "Don't allow". Each answer works; no second question comes (D48).
- [ ] **Bounce tracking.** [local page] A server redirect and a page that sends itself on with `location.replace` between two other sites: the bounce is noted on the page the tab landed on; after the grace period (an hour; set the record's time back in the DB for a test) both trackers' cookies are gone. Used sites (a click) and signed-in sites are exempt (D49).
- [ ] **Scrub button.** Presets (Dev refresh and the rest), Scrub's options pane (this site or the exact origin), per-cookie delete, the cache of the persona (D17, S8).
- [ ] **Scrub, all personas.** Scrub "all personas" clears both personas' data when each has a tab open; a persona with no tab is named and skipped (site-data spec row 101).
- [ ] **Scrub on close.** "Scrub on close" fires only at the site's last tab, not before (site-data spec row 102).
- [ ] **Storage manager.** Settings › Sites: sizes per site and persona, sort, search, multi-select, clear. Compare the sizes with the tests/scrub fixture: they add up as Chromium counts them (site-data spec row 103).

## 7. Vault

- [ ] **Save offer.** [local page] Sign in on `tests/agent/vault.html`: the Save, Update or Never pane shows after the next page (or the same frame, with no password field). Choose Save: next visit offers the login (M5, PR 74).
- [ ] **Never save.** Choose Never for a site: no offer there again (PR 74).
- [ ] **Fill dropdown.** [local page] `tests/agent/fill.html`: a login field lists the site's logins (the persona's first, other personas' with "Open in"). A pick fills the form; nothing fills on a look-alike site, and a warning shows (D62).
- [ ] **Sign in as.** [local page] A signed-out page asks for the password: "Sign in as" in the top bar fills and submits in one click (D62; site-data spec row 216; in Renegade itself: the owner's check).
- [ ] **Password generator.** [local page] A sign-up form with a `new-password` field: the first row of the list puts a 20-character password in; Settings › Vault sets the length and classes (PR 89).
- [ ] **Identities.** Settings › Vault: add an identity; on a contact form (`tests/agent/contact.html`) a pick fills the shown fields, sends nothing (PR 93).
- [ ] **File holds no clear text.** Search `vault.db` in the profile for the username and the site of a saved login: neither appears (site-data spec row 211; D60).
- [ ] **Import.** Settings › Vault (import): a CSV from Chrome, Edge, Firefox, Bitwarden or 1Password (`tests/fixtures/vault/`): the count and the duplicates are right (D63).
- [ ] **Export.** Export Renegade's encrypted file (a passphrase) to Downloads; Chrome's CSV export is offered only behind a master password (D63).
- [ ] **Health.** Reused and weak passwords are listed (D63).
- [ ] **Breach check.** [network] Settings › Vault › Check passwords: off by default; on a press it asks Have I Been Pwned by the SHA-1 prefix of each password (D64). Say yes first.
- [ ] **Master password.** Set it, lock, unlock. Auto-lock after 15 minutes without use. A locked vault's list row opens Settings (D60).

## 9. Extensions (M9)

Items 1 to 9 are the M9-end hand check (m9 handoff). Each needs the running app.

- [ ] **1. Popups.** Open an extension's popup from the tray: its content paints; typing works; after a tab switch the popup acts on the new tab (D88).
- [ ] **2. Context menu.** Click an extension's context-menu entry: it reaches the extension (D89).
- [ ] **3. Badges.** Switch tabs from the sidebar: the badge shows on the right tab. A worker Chromium stopped when idle leaves a stale badge and no click: note it (D89).
- [ ] **4. Adopt path (D86).** A window Chrome makes on its own becomes a Renegade tab only when an extension opened it.
- [ ] **5. Live installs.** A `.crx` file installs (D93); a store listing via "Add to Renegade" installs (D87); the probe from a folder works. [network] for the store.
- [ ] **6. Unpacked id.** The id of an unpacked extension is the same as Chrome's own for the same folder (⚠ not compared yet, D85).
- [ ] **7. Worker after an update.** An unpacked extension's worker keeps its first-installed script across restarts, even after its files and version change. Compare with Chrome (D85).
- [ ] **8. Header edits (D100).** Can an extension's `modifyHeaders` put back a header Shield removed (Referer, cookie)? ⚠ Not checked: note the result.
- [ ] **9. Compatibility.** Install and use, through Renegade's own installer: Bitwarden, 1Password, Dark Reader, Grammarly, Privacy Badger, SponsorBlock, Return YouTube Dislike, Google Translate, React Developer Tools, uBlock Origin Lite. Move each into the README's Compatibility table with its result.
- [ ] **Shield before extensions (D100, fixture `tests/fixtures/extensions/shield-first`).** Confirmed live already; re-check that an extension's `allow` rule does not let a Shield-refused request through.
- [ ] **Store install flow (D87).** Settings › Extensions: add a store listing by its address; Google's proof and the listing's id are required; updates are checked daily (Check now); an update that asks for more waits for a yes.
- [ ] **Tray (D88).** The tray's pinned buttons and the puzzle piece for the rest; Options in Settings; the install and update questions in plain words.

## 10. AI (M6)

Needs [AI model] unless said. The cloud provider is not in this round (see section 13).

- [ ] **Use a local model.** Settings › AI: detection lists the local runtime; "Use it" with the role picker; the activity indicator shows in the top bar while it works (D80, D99).
- [ ] **Managed Ollama.** [Ollama installer] Settings › AI › managed setup: sizes, expected speed, progress, removal. The install folder is an owner decision: `<profile>\ai\Ollama` or `%LOCALAPPDATA%\Programs\Ollama`. ⚠ The silent installer arguments are not run yet: confirm they install per user without a window and without starting the tray app, and that `unins000.exe` removes it (ai.md).
- [ ] **What was sent.** Settings › AI › What was sent: each request by feature, kind, where, when, size, cost; no content; seven days; clearable (D99).
- [ ] **AI off, nothing runs.** AI off: no AI feature runs and nothing is sent; the idle capture (section 12) shows no AI traffic.
- [ ] **Hints, AI off.** The first time an ad is reported (Report) and the verifier gives up on a page: the hint line shows once a run, with Enable and Don't show again (D106).
- [ ] **Hints, AI on.** The same two moments: "Let the AI fix it" shows each time (D106, D107). The verifier's "needs attention" on a rebuildable page offers "Rebuild it without the ads?" (D109).
- [ ] **Triage.** [AI model] Open at least three tabs on one topic across a trail, open the triage sheet: "Group these N tabs: *name*" is proposed; applying it names the trail (D83).
- [ ] **Session summary.** [AI model] A saved session gets a one-line "where you left off" under its name in the sidebar (D83, migration 0020).
- [ ] **Recall.** [AI model] Type a phrase in the address bar: "From your history" rows appear below the others, after the answer comes (D82).
- [ ] **Page gist.** [AI model] A settled page is found in history search by its content, not only its title; a burner's pages are never gisted (D144).
- [ ] **Forge.** [AI model] On an ad-heavy site: "Fix with AI" in the Shield pane (D146 label). The fix is tried on a reload, judged by the verifier; a fix whose selectors matched nothing fails (D107). The fix is kept and reused without the model on the next visit (D84).
- [ ] **Forge and injected text.** Local pages `tests/fixtures/injection/` (four pages that try to fool a model): Forge refuses every fooled answer with a named reason (D81).
- [ ] **Reforge.** [AI model] "Rebuild this page without the ads" on an article: `renegade://reforge` shows the article, readable; links in it open rebuilt; the verifier's "can't be cleaned" offer appears when Forge gives up (D95, D96, D97). `renegade://reforge` runs no script (its CSP).
- [ ] **Players.** A non-video page with an embedded player from a host the `players` limits name: the rebuilt page shows "Play on <host>" in its place (D108).
- [ ] **Passive drift (D98).** A site's fix that stopped working: after three pages in a row miss it, the Shield pane offers "This site's fix stopped working. Fix it again?"; the click re-asks; Settings › Shield › Site fixes marks it drifted.
- [ ] **Re-ask without a click (D105).** Settings › AI › Fix sites again without asking: on: a drifted fix is repaired in the background and tried on the site's next page. Off by default.
- [ ] **Schedule (D148).** Settings › AI › Check site fixes while you're away: on. Leave the computer idle for 5 minutes on mains power. Expect: a site's check loads in a hidden view, unseen, silent, without taking focus; its page settles before the 120 s timeout despite Chromium's freezing (⚠ not checked: freezing may cause a timeout); the window stays open with its last tab; Settings › Shield › Site fixes shows "Checked …" for it (D148).
- [ ] **Schedule, user active.** Move the mouse: the schedule does nothing; on battery it does nothing (D148).
- [ ] **Translate a page (D177).** [AI model] Settings › Languages › Translate with AI: on. Open a German news site (or any page not in your languages). Expect the "Translate this page?" pane and the translate button in the top bar; Translate: the text turns English in place, part by part, links and buttons still work, an endless list's new items are translated as they come, the Shield panel says "Translate: from German to English, by …". Show original: every text is back. The next article on the site is translated without asking. Never translate German: no offer on German pages; Settings › Languages lists it with Offer again. A burner's tab: no offer.
- [ ] **Translate on this computer (D177, D178).** The models download from the packs repository's `translate-models-20261204` release. Settings › Languages › Translate with AI: off, Translate on this computer: on. Open a German page and Translate: the pane stays and says "Downloading the translator for German: … MB", then the page turns English in place; Shield panel: "by Renegade, on this computer". A French page, translated to English: only French's model downloads. Settings › Languages: "Translator files: … MB", Delete: gone, the next translation downloads again. A burner's tab: offered and translated on this computer.
- [ ] **Visit counts as a check.** A visit to a site with a fix counts as that day's check (D148).

## 11. Updates and installers (M8)

- [ ] **Settings › Updates.** Version and where the check stands; Check now; Automatic, Ask first, Off (D132).
- [ ] **Update, Ask first.** [update source] Point the source override at a local update source with a newer build (D132). Expect the update to ask; Restart now starts the launcher on the new version.
- [ ] **Health (D72).** [update source] A new version still running after a minute is kept; a version that dies within that minute is rolled back to the previous one. ⚠ "Shows a window" is not part of the check (the launcher cannot tell).
- [ ] **Per-user installer (D74).** `scripts\package.ps1 -Release` (with Inno Setup 6 installed): install per user, start from the shortcut, uninstall. Expect the uninstall to remove the install folder.
- [ ] **Default browser (D166).** Install, then Windows' Settings › Apps › Default apps: Renegade is listed; Renegade's Settings › General › Default browser says it is not the default, and Make default opens that page at Renegade. Set it for HTTP and HTTPS; back in Renegade, the row says it opens your links. With Renegade running, click a link in another app (a mail, a chat): it opens as a new tab in the window you used last, which comes to the front. Close Renegade and click another: Renegade starts with the saved tabs and the link. Double-click an `.html` file set to Renegade: it opens as a `file:` page. Uninstall: Renegade is gone from Default apps.
- [ ] **WebXR grant, installed build (D72, S6).** Installed debug build, `RENEGADE_LOG=debug`: a page runs `navigator.xr.isSessionSupported('immersive-vr')`. `engine.log` has no "Sandbox cannot access executable".
- [ ] **WebXR grant, portable zip (D74).** The same check on the portable zip: the launcher grants its folder at start.
- [ ] **Update from GitHub (D169).** After 0.1.2 is published with the flat update tree: an installed 0.1.1 (from its installer) finds 0.1.2 at Check now, fetches only what changed and is ready after Restart now. Before that, with only 0.1.1 published and installed: Check now says Renegade is up to date.
- [ ] **Update source override (D132). Settings › Updates: the source and its public key show; the override accepts a fork's source.
- [ ] **Licences (D179).** Settings › About › Third-party notices opens `renegade://licences/`; in a packaged build its two links show Chromium's credits and the Rust crates' licences (`target\package\Renegadeersions\<version>\` has `THIRD-PARTY-NOTICES.md`, `LICENSE`, `CREDITS.html` and `third-party-rust.txt`). In a `cargo run` build the crates' link is a 404.
- [ ] **Signing (D130).** ⚠ The Authenticode certificate is not trusted yet: the bootstrap and DLL stay unsigned (CEF refuses an untrusted signature). Check the launcher and installer signature only if the owner has a certificate; otherwise skip.

## 12. Platform pages and the idle network check

Run on the sandboxed release build with a fresh profile (`--profile=profile\platform`), before any release. The full text is in `tests/platform/README.md`.

- [ ] **The 13 web platform pages.** `chrome://gpu` (hardware accelerated, sandboxed); `chrome://sandbox` (renderers Lockdown, Untrusted); webglreport.com (WebGL 2, real GPU named); the WebGPU rotating cube; the three.js keyframes and Babylon scenes at refresh rate; Shadertoy; a Unity WebGL game plays past the logo (listen to it); WebRTC data channel (and camera calls if a camera is there); a WebAudio demo (listen to it, a click starts sound); the WebCodecs GIF; squoosh compresses (`crossOriginIsolated` is `true`); YouTube plays AV1 or VP9. Vimeo and Twitch do not play yet (no H.264 in the stock engine, O3, M12). Write what failed in the fix pull request.
- [ ] **Idle capture, 10 minutes and a restart.** `powershell -ExecutionPolicy Bypass -File tests\platform\idle-capture.ps1 -Minutes 10` (about 21 minutes in all). Pass: "Windows saw" shows nothing for the restart; the net log shows only what the script lists (the first-start list downloads, `wpad:80`, the component updater's closed port, UDP connects to port 443). Fail on any other host name, URL or address. Never commit the raw `netlog-*.json`.
- [ ] **Tab input after minimize and cover.** `powershell -ExecutionPolicy Bypass -File tests\platform\tab-input.ps1 -Exe target\sandboxed\release\renegade.exe` with [display on]: "All 3 checks passed".
- [ ] **Identity costs no drawing.** Serve `tests/platform/identity-perf.html` (`python -m http.server 8792 --bind 127.0.0.1`), start Renegade as the platform README says. Pass: draw calls and render passes differ by no more than the runs differ; the made-up card with identity on, the real one off; `maxBufferSize` the same both ways. Read-backs cost more with identity on (the README gives the M3 numbers).

- [ ] **Certificate revocation (D150).** Start Renegade, then open a page whose certificate the `crlset` pack revokes (any entry of the seed CRLSet, or a site from Chromium's revocation test list). Expect: "Your connection is not private" with `NET::ERR_CERT_REVOKED` and no way past; the engine log says `Component ready` for the CRLSet. The very first page of a start may load before the CRLSet applies (S10). The idle capture above must still show only the component updater's closed port now that components register (D150).

- [ ] **H.264 on our own engine (M12, D149).** Build with `$env:CEF_PATH` at the output of `scripts\build-engine.ps1` (engine-build.md), run `tests\platform\engine-check.ps1` (all `pass`), then play a Vimeo video, a Twitch stream and an Instagram reel, with sound. Expect all three to play (the stock engine shows them black or silent). Also S7's page (`cargo run -- --spike=s7` from `spikes/` with the same `CEF_PATH`): H.264 baseline and high and AAC play, HEVC where Windows has the decoder, and VP9 and AV1 still play with hardware decoding. Then the idle capture and the web platform pages above once on this build: nothing new on the wire, nothing slower.

## 12a. Android (M13)

Build with `android\gradlew.bat -p android assembleDebug` (docs/specs/android.md, AGENTS.md), then `adb install -r android/app/build/outputs/apk/debug/app-debug.apk` on a phone (arm64) or an emulator (x86_64). `adb shell setprop log.tag.Renegade DEBUG` makes logcat name every block.

- [ ] **It starts and browses.** Type `example.org`, Go: the page loads; type a few words: a DuckDuckGo search. A link from another app opens in Renegade.
- [ ] **Ads blocked [network].** First start fetches the default lists (logcat: `Shield is on`). Open a news site with ads: the ad slots stay empty, logcat lists `Block …` lines for ad and tracker hosts, and the page works.
- [ ] **The round trip's cost (S11 ⚠).** A heavy page (a news front page) loads about as fast as in Firefox for Android with uBlock Origin. If it is clearly slower, say so: the fallback is the filter engine inside the extension (WebAssembly).
- [ ] **Stand-ins and rewrites (S11 ⚠).** A page whose ad script EasyList replaces with a stand-in (a `$redirect` rule) still works; a link with `utm_` parameters lands without them.
- [ ] **Address bar.** After visiting a site, typing the start of its name lists it first; picking the row opens it. History survives closing the app.
- [ ] **Idle capture, Android [network].** Start the app, leave it idle 10 minutes with a capture on the network (a proxy or the router): nothing but the first list fetch. Gecko's Remote Settings, captive-portal and connectivity checks would show here (S11 ⚠).
- [ ] **Personas, side by side.** Serve the repository (`python -m http.server 8000 --bind 127.0.0.1`, `adb reverse tcp:8000 tcp:8000`) and open `http://127.0.0.1:8000/tests/android/sign-in.html`. Sign in as one name; the persona chip › New tab as… › + New persona, same page, sign in as another. Switch between the two tabs from the chip and reload: each still shows its own name in cookie, localStorage and IndexedDB. Checked on the emulator; on a phone, also a real site (two accounts at once).
- [ ] **Burner [device].** Chip › Move this tab to… › ⚡ Burner on that page: it starts signed out; sign in as a made-up name, close the tab from the chip, then `adb shell run-as org.renegade.browser grep -rl <the name> .` finds nothing. Shield still blocks in the burner (logcat `Block …` on a news site).
- [ ] **Vault on a phone [device].** With a fingerprint enrolled: sign in on the test page, Save, unlock with the fingerprint; send the app to the background, come back, sign out, tap the username field: Unlock, fingerprint, tap the login: both fields fill. Checked on the emulator with the PIN. Also: nothing of the password in `adb logcat`; with the screen lock removed, the vault says it did not open (and the file is still there).
- [ ] **Widevine and H.264 (S11 ⚠).** A Netflix trailer or another DRM page, and Instagram videos, play.
- [ ] **Installed size** of the arm64 install, for S11.

## 13. Known limits and what is not in this round

Expect these; check only that nothing got worse.

- Per-site zoom reaches the disk about ten seconds after a change: a change just before closing is lost (S6).
- `view-source:renegade://…` is blank (S6, Chromium never asks for it).
- A restored tab has no back and forward (D51).
- Sidebar: not collapsible to icons (experience.md).
- A drop onto another window lands at the end of its tabs, not at a place among them (D143).
- Permission prompts are Chrome's bubbles except geolocation (D19, D48).
- Owner decisions still open (ROADMAP, Blocked on the owner): the managed Ollama folder; the Ollama installer's silent arguments; the first live cloud call (a yes first); O10 (the nudge card and house ad, M10).
- Not built and not in this round: M8's first real release (owner secrets, `UPDATE_SIGNING_KEY`, the Authenticode certificate); M9's leftovers (`chrome.permissions.request`, the per-persona "run in", `.zip` and file drop); M11 (macOS, Linux); M12's further engine patches; M13 (mobile).
