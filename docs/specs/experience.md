# The experience

> Lives in `ui/` (shell UI) and `renegade-app`. Milestones: M1 (window, first run), then each feature adds its part.

This is the product seen from the chair. Feature mechanics are in the other specs; this one says how they fit together into something that feels new.

## Design position

1. **The browser takes the side of the person using it.** Against ads, trackers, banners and walls, openly and with some humour.
2. **Defaults do the work.** A new user gets every protection with zero configuration. Settings exist for people who want them.
3. **Show what you did.** Every protection is visible and explains itself in one sentence. Nothing is silently broken or silently allowed.
4. **Never trap, never lose.** The user always reaches the site; closing a tab never loses it; every automatic action has an undo.
5. **Fast and quiet.** No onboarding tours, no pop-ups about ourselves, no "what's new" tabs.
6. **Flat, dark and quiet to read** (D120). Only what matters is on screen; the rest is a click away.

### Look

The tokens and shared components are in `ui/base.css`, imported by the shell (`shell.css`, `list.css`) and by the `renegade://` pages (`page.css`). Nothing else picks a colour, a size or a speed.

- **Surfaces:** dark anthracite in close steps: the window `#131315`, a panel `#1a1a1d`, a raised control or card `#222226`, hover `#2a2a2f`, selected `#303036`. Edges are 1 px hairlines a step lighter (`#2e2e34`; inputs `#3d3d45`). No gradients on surfaces; one soft shadow, on dialogs, menus and popovers only.
- **Accent, orange to red:** `#ff7a1a` for primary actions, focus rings and selection; `#f86b60` for danger and blocked; `#ff6838` between them for states and counts. Text on an accent fill is the window colour, not white (white on this orange is under 3:1).
- **Contrast,** checked on the window colour: text 15.7:1, secondary 7.2:1, long text 6.4:1, accent 7.1:1, danger 6.4:1; a control's edge where nothing else shows it (a toggle that is off, a checkbox) 3.8:1. Text stays at 4.5:1 or more on every surface up to a selected row (D113).
- **Type:** one sans (Segoe UI Variable, then the system's), a mono (Cascadia Mono, then Consolas) for addresses and keys. 11, 12, 13, 15 and 20 px; 13 is the body. No web fonts: nothing is downloaded or bundled.
- **Shape and space:** radius 6 px (8 px for cards and dialogs); spacing in steps of 4, 8, 12, 16, 24, 32 px. Controls are 30 px high.
- **Motion:** 120 ms for hover and toggles, 180 ms for panes and dialogs, ease-out. None under reduced motion.
- **Words:** one line per setting, its explanation one small dim sentence. Longer text goes behind "Learn more" or a tooltip. An empty state is one dim line.
- **Mark** (D124): `ui/logo.svg`, a one-line R whose leg breaks out through the corner of its anthracite tile, orange to red. It is the app and window icon, the installer's, the `renegade://` pages' favicon, a `renegade://` tab's tile, and it sits beside the name in the sidebar and on the welcome page. `scripts/icon.py` makes the Windows `.ico` from it.
- **Icons:** thin 1.5 px line icons on a 16 px grid, drawn for Renegade in `shell.css` and filled with the text colour (D121). No emoji in the interface.
- **Panes:** a dim uppercase heading, then controls; no explanatory sentences. What a control does that its label cannot say is its tooltip. The pane's main action is the accent button.
- **Keys:** a command shows its key next to it: the address bar's command rows (the key as rebound in Settings › Shortcuts), Peek's buttons.
- **Settings** (D122, D112): a left navigation of sections ending in About (version, licence, source), one shown at a time, and a search field (`/`) that filters settings by label across all of them. Each setting is a row: label, one dim sentence, control; the rest behind "Learn more". Extensions (D123): one Add box, the install question as a dialog, installed extensions as cards, each with the extension's own icon while it is on (D112).
- **Other pages** (D125): the welcome page is one centred column ending in Continue; the new tab is the home page of cards (D157, New tab page below); the AI's setup shows each road as a card with its fields; a rebuilt page is dark on the token colours, in the system sans.
- **Components:** button (plain, primary, danger, ghost), text field and select, checkbox, radio, toggle (a checkbox with class `switch`: still a checkbox to a screen reader), segmented control, card, setting row, dialog (the native `<dialog>`), menu, badge, key (`<kbd>`), empty state.

**Light theme** (D114): the same components with other token values, in `ui/light.css`: cool light greys (the window `#ffffff`, a panel `#f6f6f7`, raised `#efeff1`, hover `#e6e6e9`, selected `#dcdce0`; hairlines `#e2e2e6`, inputs `#cdcdd3`), text `#18181b`, secondary `#4b4b53`, long text `#5a5a63`, and the darker end of orange to red: accent `#a83608`, between `#b4321a`, danger `#b42323`, with white text on them. Contrast on the window: text 17.7:1, secondary 8.6:1, long text 6.8:1, accent 6.6:1, between 6.2:1, danger 6.6:1, a control's edge `#7c7c86` 4.1:1, white on the accent 6.6:1. Text stays at 4.5:1 or more up to a selected row, controls at 3:1 or more up to a raised surface. `python scripts/contrast.py` prints every pair for both themes and fails if one falls under its minimum.

## The window

```
┌──────────────┬────────────────────────────────────────────────────────────────────────┐
│ ◈ pinned     │ ‹ › ⟳  [● acme-work ▾] 🛡12  github.com/acme/repo            🧹 ⋯ 🧩 │
│──────────────│────────────────────────────────────────────────────────────────────────│
│ ▾ diskvibe·6 │                                                                        │
│   ▪ repo     │                                                                        │
│   ▪ issue 41 │                                                                        │
│   ▪ pull 57  │                         the web page                                   │
│ ▸ trip · 9   │                                                                        │
│ ▸ gpu · 11   │                                                                        │
│ ▪ inbox      │                                                                        │
│──────────────│                                                                        │
│ Shelf  · 214 │                                                                        │
│ Sessions · 7 │                                                                        │
│ ＋ New tab    │                                                                        │
└──────────────┴────────────────────────────────────────────────────────────────────────┘
```

- **Sidebar:** pinned tabs, trails, then the shelf and sessions. Resizable, collapsible to icons, hideable with a shortcut.
- **Top bar**, left to right: navigation; the **account chip** (persona and account); the **Shield** button with its count; the address; then **Scrub**, the page menu, and the extensions tray.
- That is the whole chrome. No bookmarks bar by default, no extra toolbars.

## The site card

Clicking the address (or the lock) opens one card that gathers everything Renegade knows and can do about the current site:

| Section | Shows | Does |
|---|---|---|
| **Who you are here** | Persona, account, the fictional identity this site sees | Switch persona, tell the truth, open a burner |
| **Shield** | Ads, trackers, cookies and sponsored items handled; compromises | Pause, fix with AI, rebuild |
| **Data** | Cache and storage sizes, cookies, permissions | Scrub, presets, rules |
| **Fixes** | Recipes active on this site | Disable, roll back, edit |
| **Login** | Saved logins for this site | Sign in as, manage |

One place per site, instead of five menus.

### Popups

The top bar's Shield button, account chip, lock and Scrub arrow each open a small popup under themselves, not a pane at the bottom of the sidebar: the eye stays where it clicked.

As built (M10, D146): the Shield panel (and the report form it opens), the persona switcher with the identity card, the site card and Scrub's options are panes of one page, `renegade://shell/panel.html`, in a window over the tab that each window makes the first time (D16: the page covers everything under the top bar, so shell HTML cannot draw there). One pane shows at a time; the popup hangs 4 DIP under its button, from the button's left edge, moved left to stay 8 DIP inside the window, as wide as its pane (320 DIP, the site card 340) and as tall as its content, cut to the room below (it then scrolls). It fades in over 180 ms, a little scaled and raised (none under reduced motion). It has the keyboard while it shows: its first control takes it, Tab moves through it. Esc closes it, and so do an action that is done (a persona picked, a burner, Manage, Edit), a click anywhere else (the page, the shell, another program), and its button again. Closed by Esc or an action, a popup the keyboard opened gives the keyboard back to its button, one a click opened gives it to the page; closed by a click elsewhere, the keyboard stays where that click put it. Report in the Shield popup, Details and Presets and rules in the site card switch the same popup to that pane. The buttons say whether their popup is open (`aria-expanded`, `aria-haspopup`). The popup's page links `theme.css` and `user.css` and is reached by Apply and theme changes like the shell. The copy is shorter: Fix with AI, Rebuild without ads, Report, Another account, Burner; the Close buttons are gone (Esc and a click elsewhere). Not popups yet: the peek, the "already open" and "save login" offers and the location question, which take no keyboard and wait for an answer; they stay in the sidebar. The downloads have their own page since D172.

As built (M10, D110): the lock before the address opens the card (a popup under it since D146); a click in the address still edits it. Who you are here shows the identity this site sees and the account, with a persona select, Tell the truth (the hardware; the persona switcher has the other scopes) and Burner. Shield shows the page's counts, with Pause (the site), Fix with AI and Rebuild (with AI), and Details (the Shield panel). Data shows the storage size, with Scrub (the button's preset), Sign out and Presets and rules (Scrub's options). Fixes lists the site's recipes with an on switch, Roll back and Edit (Settings › Shield). Login lists the usernames saved for the site, with Sign in as and Manage (Settings › Vault). Esc closes it. Not yet: cookie counts, the cache's size and permissions in Data.

## The address bar

One box does navigation, search, tab switching and commands. Its ranking rule (habit first) is in [tabs-and-omnibox.md](tabs-and-omnibox.md). It also accepts commands in plain words: "clear this site", "new burner", "sleep other tabs".

## First run

Five short screens, each one question, each skippable with the safe default:

1. **Welcome.** One sentence on what Renegade does.
2. **Brain.** The AI setup: [ai.md](ai.md).
3. **Search.** Pick a search engine. Suggestions are off unless switched on.
4. **Bring your stuff.** Import bookmarks, history and passwords from another browser. Optional.

> As built (M4): bookmarks and history import from Settings › Import (its own section since D157; under History and bookmarks before) ([tabs-and-omnibox.md](tabs-and-omnibox.md#bookmarks)), passwords from Settings › Vault (M5); the first run offers both since M10. Since D156 the import also brings open tabs, sign-ins and passwords straight from the browser, from every profile, and "Import everything" leads screen 4.
5. ~~**One question.** The house-ad consent.~~ Dropped: there is no house ad (D152).

Then the browser, with one persona and everything on.

The welcome page is an ordinary tab: the sidebar and the toolbar show around it, as around any page (checked on a fresh profile with the debug build and with the sandboxed release build, 2026-11-30). Full screen (F11) hides them, as for any tab.

As built (M10, D111): `renegade://welcome/` opens once, on the first start, with screens 1 to 4, one at a time (`welcome.js`): Back and Next between them, "n of 4" and Skip all above, Start browsing on the last. Each choice is kept as it is made, so Next with nothing chosen keeps the default and Skip all leaves everything as it is. Bring your stuff has the same two imports as Settings (`import.js`, shared): from another browser on this computer (since D156 "Import everything" first, with the persona sign-ins go into, then one profile with its kinds ticked), and logins from a CSV or Renegade file. Screen 5, the house-ad question, waits for the owner's answer to O10; until then there is no house ad to consent to.

Implemented first (M1): `renegade://welcome/` with screen 3 only (the search engine, from the `search` pack). The choice can be changed in `renegade://settings/`, opened from the sidebar, which also has the Secure DNS switch (ARCHITECTURE §12). The tabs and the window come back at every start.

## New tab page

`renegade://newtab/` is what a new tab shows and the home page: one page (D157). At the top, the mark and an address field (an address or a search, in this tab, as the address bar would). Under it, cards, two columns wide (one when narrow), each a heading, its link, one dim line, then its contents:

- **Shield:** requests blocked today and in all (blocked or answered with a stand-in, every tab), and a link to Settings › Shield.
- **Identities:** each persona as a chip with its colour and name; a click opens a new tab in it. A Burner chip opens a new burner tab. Manage links to Settings › Privacy and personas.
- **Recent:** the 8 pages visited last, newest first. **Frequent:** the 8 places with the most habit, as the address bar ranks them and opens them. Both leave out forgotten, expired and never-suggested places. A link opens in this tab (Ctrl or middle click: a new one).
- **Restore:** the tabs and windows open at the end come back by themselves at start (Sessions), so the card offers what does not: the 8 tabs closed last (the shelf; a click reopens one) and the saved sessions (a click reopens one, its × deletes it; "1 tab", "3 tabs").
- **Import from another browser:** with fewer than 20 pages in the history, a card above the others with the accent's edge and a button to Settings › Import; after that, a small link at the bottom.

The page asks the app for its data (`rpc/get`) when it loads and each time its tab shows again. Its commands (`get`, `go`, `newTab`, `unshelve`, `resumeSession`) are answered only to the page itself: the request must come from the main frame of `renegade://newtab/`, like Settings'. Titles are text; only `http` and `https` addresses become links. Shield's counts are kept in the setting `shield.blocked` ("total day today", the day in UTC), written at each page start when they changed, so a crash loses at most the current page's. Keyboard: every chip, link and button is in the tab order with a visible focus ring; the cards are sections named by their headings; the counts are a description list.

## Tone

Product copy can have personality: the Shield panel can say it "ate 214 cookies". It must stay accurate. A message never overstates what was protected (see the plain statement about IP addresses in [personas.md](personas.md)) and never hides a compromise.

Specs, settings labels and error messages are plain and literal.

## Keyboard

Standard browser shortcuts work as people expect (new tab, close, reopen, find, zoom, address bar). Implemented so far (M1): Ctrl+T, Ctrl+W, Ctrl+Tab, Ctrl+1 to 9, Ctrl+L, F6, Ctrl+F (find), Ctrl+P (print), Ctrl+plus, Ctrl+minus, Ctrl+0 and Ctrl+wheel (zoom), F11 (full screen), Ctrl+U (page source, in a tab), Ctrl+J (the downloads page, [downloads.md](downloads.md), D172). Additions:

| Shortcut | Action |
|---|---|
| Ctrl+K | Find anything |
| Ctrl+Shift+Delete | Scrub with the default preset |
| Shift+click a link | Peek |
| Ctrl+Shift+N | New burner tab |
| Ctrl+Shift+A | Persona switcher |

All shortcuts are rebindable in Settings.

Implemented so far (M1, `crates/renegade-app/src/browser.rs`), with Chrome's keys: Ctrl+Tab and Ctrl+PgDn next tab, Ctrl+Shift+Tab and Ctrl+PgUp previous tab, Ctrl+1 to 8 a tab by position, Ctrl+9 the last tab, Ctrl+W and Ctrl+F4 close the tab, Ctrl+T a new tab with the address bar ready, F6 moves the keyboard between the address bar and the page, Ctrl+L, Ctrl+K and Alt+D move it to the address bar, Ctrl+D bookmarks the page. Tab past the last field of the page or the shell moves on to the other. The app sees each key before the page (`EngineDelegate::on_key`) and claims only these. Chrome's own shortcuts that would open Chrome windows or pages (Ctrl+H…) do nothing; Ctrl+N opens a Renegade window (D140) and Ctrl+Shift+T reopens the tab or window closed last (D167).

As built (M10): Ctrl+Shift+N opens a new tab page in a new burner (each press its own burner); Ctrl+Shift+Delete does what the Scrub button does (the site's default preset, else Dev refresh) on the showing page, and nothing on a page with no site; Ctrl+Shift+A presses the account chip, which opens the persona switcher with the keyboard on its first persona (Esc closes it; since D146 the popup has the keyboard, so the key again does nothing there). Ctrl+K is the address bar, which is "find anything". Shift+click on a link peeks (M3). Ctrl+Shift+B hides the sidebar, or the tab strip when the tabs are along the top, and shows it again (Chrome's key for showing and hiding its bookmarks bar); the choice is kept (`shell.sidebar_hidden`). A hidden sidebar still shows while one of its panes (the peek, the "already open" and "save login" offers, the location question) is open, as with the strip; Shield, Scrub, the persona switcher and the report form are popups since D146. Settings › Shortcuts lists the commands with their keys; Change waits for the next key pressed on that page (with Ctrl or Alt, or a function key; Esc gives up), Reset gives the command its own keys back. A rebound command takes that one key, and its own keys go back to the page; a key one command takes, another rebound command loses. Kept in the setting `shell.shortcuts` (JSON, command name → key). Ctrl+1 to 9, Esc and Ctrl+Enter (a peek) are not rebindable. Since D174 the list also has Back (Alt+←), Forward (Alt+→), Reload (F5, Ctrl+R), Stop loading and Duplicate the tab (no keys of their own), which mouse gestures use too. Moving the showing tab (D135): Ctrl+Shift+PgUp and Ctrl+Shift+PgDn up and down among its siblings (Chrome's keys), Alt+Shift+→ under the tab above, Alt+Shift+← out of its trail. The sidebar's edge drags it wider or narrower, per window, kept with the session (D165). Not yet: collapsing it to icons.

Shell UI v0 (M1, `ui/`): the sidebar lists the tabs (a letter for an icon, the page title, a close button; middle click closes), with New tab at the bottom; the top bar has back, forward, reload (stop while loading) and the address bar. A new tab shows `renegade://newtab/` with the address bar focused. The address bar opens what looks like an address (a domain gets `https://`, `localhost` and IP addresses `http://`, anything with a scheme as typed) and searches everything else with the search pack's engine.

## Mouse gestures

As Vivaldi has them (D174): hold the right mouse button, draw a stroke, let go, and an action runs. A right-click that does not move opens the context menu as always. On by default; Settings › Gestures turns them off.

- **Strokes** are moves up, down, left and right (at most eight). A move counts once the pointer has gone the distance from where the last one ended, mostly along one axis (within about 37°; nearer the diagonal it counts for nothing and the stroke starts again from there), so a shaky hand still draws one move. The distance is the sensitivity: High 16, Medium 30 (the default) or Low 50 DIP, in the screen's pixels. A stroke shorter than that is no gesture: the menu opens.
- **While drawing**, a faint orange trail follows the pointer (Show the trail, on by default) and the gesture's arrows and its action's name show by the pointer. Esc gives the gesture up: nothing runs, and no menu opens.
- **Defaults:** ← Back; → Forward; ↑ ↓ Reload; ↓ → Close the tab; ↓ New tab; ↑ the link the stroke began on in a background tab, or else the page scrolls to its top; ← ↑ Reopen the closed tab or window (D167); → ↑ Next tab; ← ↓ Previous tab; ↑ ← Stop loading; ↓ ↑ Duplicate the tab.
- **Options**, each off by default: Alt + the left button draws too (Alt+click without a stroke still reaches the page); rocker gestures (hold right, click left: Back; hold left, click right: Forward); the wheel turned with the right button held switches tabs (towards you: next).
- **Settings › Gestures** lists each gesture (as arrows) with what it does, a list of every Shortcuts command plus the up stroke's link-or-top, so anything a key can do a gesture can. Remove takes one out; New gesture picks an action, then Draw waits for the next stroke drawn on the settings page (Esc or Cancel gives up); Reset the gestures brings the list above back. Kept in the setting `shell.gestures` (JSON: the options, the distance, moves → action); no migration.

As built (D174): the engine watches the mouse with a Win32 mouse hook on CEF's UI thread (`crates/renegade-engine-cef/src/gesture.rs`), where every tab's windows live. It sees only the messages Windows makes from the real mouse, before the page; nothing a page's script does reaches it, so no page can set off a gesture (rule 9). The page still gets the right button's press, moves and release as they are; after a stroke, the tab's context menu is cleared before it shows (the page's own `contextmenu` event still fires, as on a right-click). Alt + left's press is held back from the page, and posted back as a plain click if no stroke followed. A rocker's click is not the page's (its press and release are held back); the held button's release still is. The trail is a see-through layered window owned by the tab's window, made on the stroke's first move and gone at the release. Strokes are read by `renegade_engine::gesture` (no CEF, tested); the app (`browser/mouse.rs`) runs the action's command on the showing tab, as a key would. For ↑, the app asks the page through DevTools (`Runtime.evaluate`, `document.elementFromPoint` at the stroke's start in CSS pixels) for the link there; the answer is the page's, so only an `http` or `https` address opens. Back, Forward, Reload (also Alt+←, Alt+→, F5 and Ctrl+R, Chrome's keys), Stop and Duplicate the tab are Shortcuts commands since D174.

Limits: ⚠ not yet checked in the running app (tests/hand-check.md): that Chromium's tab windows take their mouse messages on CEF's UI thread, where the hook is, and that it opens the context menu on the release (Windows' way), after the stroke is known. A link inside a frame is not found (the frame is): ↑ there scrolls the top page. In split view a gesture acts on the tab last clicked, as a key does. Not yet: gestures in popups and panels, and drawing a gesture in Settings with Alt + left.

## Themes and accessibility

- Dark, with the orange accent (see Look), by default. Settings › General › Theme: Dark, Light, or Follow system (light when Windows' apps are light).
- The shell UI is ordinary HTML and CSS in `ui/`: anyone can restyle it, and a user stylesheet is loaded if present.
- Every control is reachable by keyboard and labelled for screen readers. Colour is never the only signal: persona stripes also carry a glyph.
- Respect reduced-motion and high-contrast settings.

As built (M10, D113): every icon button has an `aria-label` (its tooltip); buttons that show on hover also show while their row has the keyboard. The panes are labelled regions, the tab lists are lists, the address bar is a `combobox` (its list is a window that never has the keyboard, so the chosen row is said instead). One polite live region (`#announce`) says a download done or failed, the Shield count once a page has loaded, the AI starting and the address bar's chosen row; the panes' own status lines are `role="status"`. Esc closes the panes and dismisses the "already open" and "save login" offers; a pane opened from the keyboard gives it back to its button when it closes, one opened by a click gives it to the page. A Settings section picked in the navigation takes the keyboard to its heading. Focus rings are the accent (`:focus-visible`). Reduced motion turns every transition and animation off (`base.css`); under Windows' contrast themes the switches are plain checkboxes and the icons take the button text colour.

As built (M10, D114): the theme is the setting `shell.theme` (`dark`, `light`, `system`). Every `renegade://` page, the shell and its list link `theme.css` after their own stylesheet; Renegade serves it on every host: empty for Dark, `ui/light.css` for Light, the same inside `@media (prefers-color-scheme: light)` for Follow system. A change in Settings links `theme.css` again in the shell, the list and every open `renegade://` tab, rebuilt pages included, so it shows at once with no reload. Two colours that were written out are tokens now: the selection (`--selection`) and a dialog's backdrop (`--scrim`); an extension's badge keeps white text on the extension's own colour, as Chrome draws it.

As built (M10, D118): the user stylesheet is `user.css` in the profile. Every page that links `theme.css` links `user.css` after it, and Renegade serves it on every `renegade://` host, read from the file at each request; to the shell and `renegade://` frames only, never to web pages. Settings › General › User stylesheet: Show file (makes it if missing, then selects it in Explorer) and Apply (links it again in the shell, its list and every open `renegade://` tab, as a theme change does). `renegade --safe-mode` starts without it (an empty stylesheet is served) and Settings says so; deleting the file restores the default look. Limits: the pages keep their strict CSP, so the CSS cannot load anything from the web (only Renegade's own files and `data:` images), and it never applies to web pages.

As built (D166): Settings › General › Default browser says whether Renegade opens the user's links, and Make default opens Windows' Default apps page at Renegade (Windows lets only the user choose). A copy that is not installed cannot be the default and says so. See [updater.md](updater.md#default-browser-d166).

## Acceptance

- A fresh install reaches a usable browser in five screens or fewer, all skippable.
- Every item in the site card reflects the current tab and persona, and each action takes effect without leaving the card.
- The whole shell UI is operable with the keyboard alone.
- Deleting the user stylesheet restores the default look; a broken user stylesheet cannot make the browser unusable (a safe-mode start ignores it).
