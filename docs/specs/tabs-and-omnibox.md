# Tabs and the address bar

> Crate: `renegade-nav`. Milestones: M4 (everything without AI), M6 (AI additions).

Two problems, one store. Both the address bar and the tab system are answers to the same question: *where was that thing, and how do I get back to it?*

---

## Part 1: the address bar

> Implemented so far: the history and the ranking (M4, `crates/renegade-nav`), as below, and the list (M4, part one): see "As built" under The list. Enter without a row chosen does what it did in M1 (shell UI v0): Enter opens the text if it looks like an address and searches it otherwise (rules in [experience.md](experience.md#keyboard), code in `crates/renegade-app/src/address.rs`). The search URL comes from the `search` pack, never from Rust.

### The bug we are fixing

A user visits a GitHub repository called `diskvibe` many times a day. Once, they visited an unrelated site whose URL also contains `diskvibe`. They type `diskvibe`. Mainstream browsers offer the one-off page and leave the repository off the list.

That happens because those rankers let **how well the text matches** and **whether a URL was ever typed** outweigh **how much the user actually goes there**, and then cut the list short.

Renegade's rule: **habit decides the order; the text match only decides who is eligible.**

### What is ranked

Not raw URLs. A user's hundred visits to one repository are spread over dozens of URLs (issues, pulls, files). Ranking URLs splits the habit into crumbs.

- A **destination** is a place the user thinks of as one thing: a repository, a document, a channel, a project board. It is a URL prefix.
- Destination patterns come from the `destinations` pack for well-known sites (for a code host: host plus two path segments; for a docs site: the document id). For everything else: the host, refined to host plus first path segment when a host has many heavily visited siblings.
- Each URL belongs to one destination. The destination's habit is the sum of its URLs' habit. A result row shows the destination; Tab or → expands it into its most-used pages.

> As built (M4): a destination's prefix is the host without `www.`, its port if any, and as many path segments as the `destinations` pack gives that host (`packs/destinations/`: code hosts 2, Google Docs 3, Reddit 2…); its name is the last of those segments, or the host. A URL is kept without its fragment. The refinement for hosts the pack does not name (host plus first segment) is not built: such a host is one destination until ranking shows it needs splitting.

### Score

```
score(query, d) = eligible(query, d) × ( habit(d) + learned(query, d) ) × match_bonus(query, d)
```

**`eligible`** is 0 or 1: every word of the query must match somewhere in the destination's host, path, title or the titles of its pages (case-insensitive, accent-insensitive, word-prefix or substring). No match, no row.

**`habit`**, frecency with real decay:

```
habit(d) = Σ over visits v to d:  weight(v.kind) × dwell(v) × 0.5 ^ (age_days(v) / 30)
```

| Visit kind | Weight |
|---|---|
| Picked from the address bar, typed, or opened from a bookmark | 2.0 |
| Followed a link | 1.0 |
| Restored tab, reload | 0.3 |
| Redirect hop, background tab never focused | 0 |

`dwell` is 0.2 for under five seconds on the page, 1.0 from thirty seconds up, linear between. A page opened and closed at once barely counts.

> As built (M4): "on the page" is the time the tab showed while the page was there. A visit begins when a tab's address changes to a web page (`http`, `https`): another fragment of the same page, or the same address reported again, is no new visit. It ends when the tab goes elsewhere or closes, or when Renegade closes, and is written then, with its kind, its time shown and the destination's new habit, in one transaction. Kinds: `chosen` (the address bar's Enter; bookmarks later), `link` (anything the page did; back and forward too, for now), `restored` (a saved tab at start), `reload` (the reload button), `hop` (a page left within a second for another web page by a link: the redirect hop; the kind it began with passes to the page it led to), `background` (a tab never shown while the page was there). Server redirects never reach the history: the tab's address changes only for the page that answers.

**The one-off rule.** A destination with a single counted visit has its habit multiplied by 0.25. One visit is not a habit.

**`learned`**, adaptive memory: every time the user types a prefix and picks a result, `(prefix, destination)` gains a point (decaying with a 90-day half-life). When the current input starts with a stored prefix or the reverse, that score is added, weighted ×4. This is how `di` comes to mean one specific place for one specific user.

**`match_bonus`** is bounded between 1.0 and 2.0:

| Where the query matches | Bonus |
|---|---|
| Start of the host (ignoring `www.`) or start of the destination's name | 2.0 |
| Start of a word in host, path segment or title | 1.5 |
| Inside a word | 1.0 |

Because the bonus cannot exceed 2, a perfect text match on a place the user visited once can never beat a looser match on a place they visit daily. That is the fix, as arithmetic. One exception: a place the user goes to habitually (two counted visits, or a learned pick for the query) whose host or name starts with the query goes before every place that only matches elsewhere, however busy: "play" means play.google.com, not a video site with "play" in a title.

**Negative learning.** If the user is shown a row in first place and picks a lower one, three times for the same prefix, the skipped row is demoted for that prefix. Shift+Delete removes a row for good; a context menu offers "Never suggest this site".

> As built (M4): Shift+Delete in the address bar, with a place's row chosen by the arrow keys, deletes that destination from the history (its pages, visits, picks and demotions, as Forget site does for a whole site), and the rows come back without it; other rows (tabs, commands, suggestions) are left alone. A right-click on a place's row in the list puts "Never suggest this site" in the row (the list's window never takes the keyboard, so no menu of its own); clicked, that site's destinations are not ranked any more (and so never listed or completed inline), its history kept. Those sites are the setting `history.never_suggest`, one a line, listed in Settings › History with "Suggest again".

> As built (M4, `crates/renegade-nav/src/rank.rs`): input and destinations are compared lower case with accents taken off (Unicode decomposition, combining marks dropped); `http://`, `https://` at the start of the input are ignored. Each destination keeps one text to be found by: its name, its prefix, its pages' addresses (without the scheme) and every title they had this run, so ranking reads no visits. The match bonus is the first word's: 2.0 when the host (ignoring `www.`) or the name starts with it, 1.5 when a word anywhere does (after a character that is not a letter or digit), 1.0 otherwise. A learned pick counts when the input starts with its prefix or its prefix starts with the input. A demoted destination goes after every other row for that input and for inputs that start with it. Inline completion is row one's prefix, for a one-word input the prefix starts with (ignoring the scheme and `www.`), when that destination has two counted visits or a learned pick for the input, and is not demoted. Habitual destinations (two counted visits or a learned pick) whose host or name starts with the first word go before the rest. Only the best rows asked for are sorted. Picks and demotions are stored in `pick` and `demote` (migration `0007_picks.sql`). Shift+Delete and "Never suggest this site" come with the list (the next task). A destination with no visit that counted and nothing learned is not listed: one forgotten (Scrub) or expired (Keeping) stays in memory until the next start, emptied, and must not show.

### The list

Default eight rows, user-configurable up to twenty. Composition, in order:

1. **The best destination.** ~~If it is already open, the row says "Switch to tab" and shows the persona.~~ Removed at the owner's request (D91): a destination open in a tab is a row like any other, and picking it goes there in the showing tab.
2. **More destinations**, by score, at most two rows per site unless the query clearly targets that site.
3. ~~**Open tabs and**~~ **Shelved tabs** that match and are not already shown. (Open tabs removed with "Switch to tab", D91.)
4. **Bookmarks and sessions** that match.
5. **Commands** ("clear this site", "new burner tab"), when the input reads like one or starts with `>`.
6. **Search suggestions**, last, visually separate, only if the user turned them on. Plain query completions only: never sponsored, trending or shopping entries. As built (M2): the filter is `renegade_shield::sponsored::plain_completions`, with the search pack's `suggest` entries and `suggestionMarkers` (shield.md, Sponsored content); fetching comes with this spec (M4).

> As built (M4, part one; `crates/renegade-nav/src/list.rs`, `crates/renegade-app/src/omnibox.rs`, `ui/list.*`): rows 1 to 3, eight rows. The list is its own window over the tab (D16; [S6, Found in M4](../spikes/S6-shell-ui.md#found-in-m4-the-address-bars-list-window)), placed under the address bar and as wide, showing `renegade://shell/list.html`; the keyboard stays in the address bar. Each keystroke asks the app for the rows (`rpc/suggest`). A row shows a destination's own page title (or its name) and address. (It also said "Switch to tab" when the destination was open, and picking it showed that tab; removed at the owner's request, D91. Open tabs that matched were listed too, and went with it.) Up and Down choose a row, Enter opens the chosen row, or row one when it was completed inline, and otherwise what was typed, as before; a click on a row opens it. A pick of a destination row is learned for what was typed (`History::picked`), and the page opened is a `chosen` visit. Esc, a click elsewhere, another tab or a move of the window hides the list. "Input names the site" (the cap of two rows a site) means its first word starts the site's registrable domain or the destination's own prefix. A destination whose own page was never visited opens at its prefix, reached as its last page was (scheme, `www.`). Not yet: row 4 (bookmarks and sessions come with their tasks), Tab or → into a destination's pages, the twenty-row setting.

> As built (M4, part two; `crates/renegade-app/src/omnibox.rs`): commands are row 5: New tab, Open this page in a burner tab, Close this tab, Pause Shield on this site, Open settings, each what the shell's own button or menu does. They are listed when every word typed starts a word of the command's name and the input has three letters or more, or when it starts with `>` (then only commands; `>` alone lists them all). Search suggestions are row 6, off by default (Settings › Search engine, `search.suggestions`). On, the address bar asks the chosen engine's `suggest` address (the `search` pack) for what would be searched for, never for an address, through `Engine::fetch` (no cookies, not from a tab), one request a keystroke and only the last answer used. The answer goes through Shield's `plain_completions` with the pack's `suggestionMarkers`; up to three rows, kept free for them, are added below the others when it comes, so no row moves. Picking one searches for it.

Other rules:

- **Inline completion** (finishing the URL in the box as you type) happens only for a destination with real habit or a learned pick. A one-off is never auto-completed.
- **Rows do not move under the cursor.** Local results appear within one frame. Anything slower (AI, search suggestions) fills reserved space or appends below; it never reorders what is already shown.
- **Accounts.** A destination used under several personas shows a row per persona it is habitual in, labelled with the account ("diskvibe · work"). Picking it opens in that persona.

  > As built (M4): each visit keeps the persona it was made in (migration `0010_visit_persona.sql`; visits from before are the first persona's). A destination is habitual in a persona with two counted visits there or more (the one-off rule); with two such personas or more, it has a row for each, most visited first, in its place in the list. A row is labelled with the account the persona is signed in as on the site (the account chip's, M3), or else the persona's name. (~~"Switch to tab" on such a row is a tab in that persona.~~ Removed, D91.) Picking a row of another persona than the showing tab's opens it in a new tab of that persona; otherwise it opens in the showing tab, as any row.
- **Privacy.** Typing sends nothing anywhere unless search suggestions are on. Burner-persona visits are never recorded.
- **Keeping.** The history keeps a visit for 90 days by default (Settings › History: a week, 30 days, 90 days, a year, or for ever), and records nothing while switched off there. Older visits are deleted for good, at start and every hour while Renegade runs (as pages start), with the pages and destinations they leave empty, and taken out of their destinations' habit: the habit is always the visits kept, added up. The owner's choice, 2026-11-24 ("90 days is good").

### With AI

Additive, never a replacement for the deterministic first row (muscle memory depends on it).

- **Semantic recall.** Titles and a short text gist of visited pages are embedded locally. Queries that match nothing by text ("that article about delta compression") get an "From your history" section by similarity.
  > As built (M6, D82; `crates/renegade-app/src/ai.rs`, `renegade_ai::Index`): with AI set up and an `embed` model, the history's web pages are embedded by title and address, newest first, 32 a job, as background work while the address bar is used, and kept (table `embedding`). Text of two words or more is embedded as it is typed; up to three pages at a cosine similarity of 0.5 or more, not already in the list, come below the other rows as "From your history", in the room left, when the answer arrives (rows never move). Picked, the page opens in the showing tab. With a cloud provider, nothing is embedded or asked without the consent for history (Settings › AI); without it, or at the spending cap, embedding stops for the run. A page the history no longer keeps (Forget site, Shift+Delete, an expiry that leaves it no visit) loses its vector in the same write, and is never recalled; nor is a page of a site never suggested (`History::recallable`). Open tabs are embedded as the pages they show; their clustering is triage's. The gist (D144): when a page the history keeps has settled, the page agent reads the drawn text of its `article` or `main` element (else the body), whitespace made single spaces, at most 1,000 characters, once a page and only when the app asked for it; the page is embedded again as its title, address and that text, once a run, in place of the vector of its title and address alone. The text itself is not stored, only the vector, so forgetting the page forgets it. Never asked of a burner's tab, nor taken from one. With a cloud provider, only with the consents for parts of pages and for history.
- **Ask your history.** A natural-language question ("the three pricing pages I compared last week") returns a short list. Runs only when the user presses the key for it.

---

## Part 2: tabs

### What actually goes wrong with tabs

1. **Finding.** With eighty tabs, titles are unreadable and position means nothing.
2. **Fear of closing.** Tabs are used as a to-do list and as memory, because closing means losing.
3. **Mixed contexts.** Work, a purchase, a rabbit hole and a video all sit in one row.
4. **Weight.** Every open tab costs memory.
5. **Mixed accounts.** Solved by personas.

The design answers each directly.

### Structure: trails

- Tabs live in a **vertical sidebar**, as a tree. A tab opened from another tab is its child.
- A root tab and everything opened from it is a **trail**: usually one task. Trails collapse to one line and expand on click.
- A trail names itself without AI: the search that started it, or the root's destination ("diskvibe · 6 tabs"). The user can rename it.
- Each tab carries its persona's colour stripe.

> As built (D159): each tab shows its site's icon, the one a page of its host last showed: fetched by the tab itself (CEF's favicon callback, then a download in the tab's own context), kept per host in memory and in `favicon` (migration `0026_favicon.sql`), and served to the shell as `renegade://shell/favicon/<host>`. A tab not loaded yet (restored, resumed, imported) shows it too; an import from Chrome, Edge, Brave, Vivaldi or Chromium brings the icons of the tabs and pages it imports. A `renegade://` tab shows Renegade's mark, a host with no icon yet its first letter. Icons belong to the history: not kept on disk for a burner or with the history off, gone with the last of their site's history unless a kept tab (open, in a session, on the shelf) still shows the host, and gone at once with Forget site.
- Pinned tabs sit in a compact row at the top.
- A horizontal tab strip remains available in Settings for people who want it.

> As built (M4, part one): a tab opened from another (a link to a new tab, `window.open`) is its child, placed after the rest of its opener's trail, so the sidebar's order is the tree's; Ctrl+Tab and Ctrl+1 to 9 follow it. Closing a tab moves its children up to its parent; a root's first child starts the trail and keeps its name. A tab moved to another persona keeps its place. A trail of two tabs or more has a caret on its root that folds it to one line, "name · N tabs"; the showing tab's trail never stays folded; folds are not saved. Its name: the one the user gave it (double-click the folded line), else the search its root shows (any engine of the `search` pack), else the place its root is at (renegade-nav's destination name), else its root's title. Pinned tabs: a pin button on each tab; pinned, a tab leaves its trail (its children move up) and joins the icon row at the top; a link from it starts a trail of its own. The tree, pins and names are saved with the session (migration `0009_tab_tree.sql`). Part two, the horizontal strip: Settings › Tabs, "Tabs along the top instead of down the side" (`tabs.strip`, off by default). The shell moves the pinned tabs, the tabs and the New tab and Settings buttons into a row above the address bar; every tab is one in the row (no tree, nothing folded). The sidebar then shows only while a pane (Shield, Scrub, personas, report) or the downloads are open, beside the page: the tab's own window covers the page area, so nothing can float over it.

> As built (D159, owner's request 2026-11-30): **the strip at scale.** A tab shrinks to 96 px, an icon and a few letters, and no further: past that the strip scrolls, with the wheel and with two arrows at its ends that show only while some tabs are out of view (dimmed at either end). The showing tab is scrolled into view whenever another starts showing (in the sidebar too). An **All tabs** button (⌄) after the tabs opens a pane in the sidebar: the number of tabs, a field that finds them by title or address (every word typed), and the tabs found, each with its icon; a click or Enter shows it, the arrow keys move through the list, Esc closes it. Pinned tabs stay icons, before the scrolling part. On the strip the pin button is gone (Pin is in the tab's menu), close sits on the tab, on the showing one and under the pointer, and the persona's stripe runs along the tab's top edge.

> As built (D164, owner's findings 2026-11-30): **tighter tabs on the strip, mute.** A strip tab keeps no room for the tree's caret and packs its icon closer, so about 70 px of its 96 px minimum is title. Its persona's symbol (D158) shows only under the pointer, in the icon's place; the stripe along the top edge always says whose the tab is, and the tooltip and the accessible name name the persona. In the sidebar the symbol stays before the icon. A group's fold is saved with the session (`tabs.group_folded`, migration `0028_group_folded.sql`; `tabs_backup` too); named sessions open their groups unfolded. The tab's menu has **Mute tab** / **Unmute tab** (on picked tabs, **Mute tabs** / **Unmute tabs**), in both layouts: the engine's audio mute (`PageCommand::Mute`, `Unmute`; CEF's `SetAudioMuted`). A muted tab shows a muted speaker after its title; a click on it unmutes. The mute lasts as long as the tab, through a move to another persona; it is not saved with the session. Chromium unmutes a tab whose page moves to another site (its sound setting's observer clears a mute it was not given a reason for), so the shell mutes a muted tab again on every address change and at each load's end. Not built: a speaker on tabs that are playing sound (CEF 156 reports no audible state; its audio handler captures the stream instead, ⚠ untested), and Mute site (a per-persona sound content setting, with a way to undo it).

> As built (M10, owner's request 2026-11-28; D135; `crates/renegade-app/src/browser/tab_tree.rs`): tabs are dragged, in the sidebar and the strip. A tab moves with the tabs under it. In the sidebar, dropped on the top quarter of a row it goes before that tab, on the bottom quarter after it (and the tabs under it), both as its sibling; on the middle, under it, after its other children. Dropped below the last tab it starts a trail of its own at the end. On the strip and the pinned row, the left or right half of a tab says before or after. Dropped on the pinned row (shown as a dashed box while a tab is dragged, if empty) it is pinned, alone, as with the pin button; a pinned tab dropped among the others is unpinned there. Nothing drops under itself; Esc gives up a drag. A line in the accent shows where it lands, a ring the tab it goes under. A right-click on a tab (or the menu key) opens its menu, beside the row, or as a pane in the sidebar while the tabs are along the top: **Move up** (Ctrl+Shift+PgUp) and **Move down** (Ctrl+Shift+PgDn) among its siblings (the tabs with its parent, or the pinned row; Chrome's keys), **Under the tab above** (Alt+Shift+→), **Out of this trail** (Alt+Shift+←, after its parent), **Move to** each other trail by name, Pin or Unpin, Close (Ctrl+W). The keys act on the showing tab and can be rebound in Settings › Shortcuts; the menu shows the default keys. The new order is saved like the rest of the tree. A drop outside the window reaches the shell's `droppedOutside(id, screenX, screenY)`, which moves the tab to another window or a new one (Windows, below; D143).

> As built (M10, owner's request 2026-11-28; D136; `crates/renegade-app/src/browser/tab_groups.rs`): **manual groups**, above the trails. Ctrl+click on a tab picks it (the showing tab is picked with the first), Shift+click picks the tabs shown from the last one clicked; a plain click picks none again. The tab's menu then acts on the picked tabs: **Group**, **Ungroup** (the groups they are in), **Close N tabs**; on one tab, Group and Ungroup sit above Pin. Grouped, the tabs (each with the tabs under it) come together where the first of them was, after the trail or group that was there; a tab whose parent stays behind starts a trail of its own in the group; pinned tabs are left out. A group is a line in the sidebar, a dot in its colour and its name (at first the first tab's trail's name), with its tabs inset under it beside a bar of its colour; its caret folds it to "name · N tabs" (D164: a folded group still shows its showing tab; folds are saved). A double-click on the name, or its menu (a right-click on the line), renames it; the menu also picks its colour (D159: twelve, by hue then the neutrals: `red`, `coral`, `orange`, `yellow`, `green`, `teal`, `blue`, `indigo`, `purple`, `pink`, `grey`, `light`, each a `--group-*` token at 3:1 or more on the surfaces in both themes; new groups take a colour no group has, in an order that keeps neighbours apart) and ungroups it, which leaves its tabs where they are. A tab dropped among a group's tabs, on its line (first) or under one of its tabs joins it; dropped anywhere else, pinned, or at the end, it leaves it. A tab opened from a grouped tab joins the group. On the strip a group is a chip before its tabs, which carry its colour underneath; a click on the chip (or its caret, the button the keyboard reaches) folds the group there too (D164). Saved with the session (migration `0021_tab_group.sql`: each tab row carries its group's id, name and colour); a burner's tabs never are. Triage's groups (by place, and by topic with AI) are these groups now, named after the place or the topic, instead of tabs moved into one trail; a group of tabs already together is not proposed again; the undo puts the tabs, their trails and the groups back as they were.

### Closing is never losing: the shelf

- Closing a tab moves it to the **shelf** with its full state: URL, back/forward history, scroll position, persona, trail.
- The shelf is searched by the address bar like everything else, and has its own sidebar section, newest first, grouped by trail.
- Restoring puts the tab back in its trail.
- Shelf items expire after a period the user chooses (default 90 days), or never.

> As built (M4, part one; D51): a web page closed by the user (not with the window, not moved to another persona, not a burner's, not while the history is off) goes to the shelf with its address, title, persona and the name of its trail (`shelf`, migration `0012_shelf.sql`). The sidebar's Shelf section, folded by default, lists it newest first, the items of one trail together under its name; a click puts the tab back, in its persona, under the tab it was opened from when that is still open in this run, else at the end. The address bar lists shelved tabs whose address and title have every word typed, after the places and open tabs; picking one puts it back. Items expire with the history's keeping period (Settings › History). Not kept: back/forward (CEF cannot set a new tab's navigation entries, D51). Part two (D147): the scroll position too, for the shelf and for sessions (the window's own and saved ones). The page agent's top frame reports where its page is scrolled a second after scrolling stops; the app keeps the last value with the tab (a new address starts at 0, 0), so closing never waits for the page, and stores it with the shelf item and the saved tab (`scroll_x`, `scroll_y`, migration `0024_scroll.sql`). A tab put back, or restored with a session, has its page scroll there once: the app adds the place to its answer to the first `start` of the tab's top frame at that same address, and the agent scrolls once the page has loaded. Not when the address has a fragment (the page goes to its own place), not when the page is no longer at the top by then (the user or the page scrolled first), not in frames, and never for a burner (none is kept).

Once closing is safe, people close.

### Tabs age

| State | When | Effect |
|---|---|---|
| Active | In use | Normal |
| Hidden | Not the shown tab, or the window minimized, covered whole or on a dark display | Not drawn; timers at most once a second (Chromium's own throttling). Shown again at once |
| Asleep | Out of sight, and not one of the two tabs seen last; not playing sound, in a call, capturing, holding WebRTC or a lock, or on a site the user keeps running | Frozen: the page and its workers stop, except 5 s every minute; unfrozen at once when shown. Memory stays |
| Stale | Not viewed for days (default 3) | Dimmed in the sidebar |
| Shelved | Stale for longer (default 7 days) | Moved to the shelf automatically. Pinned tabs and tabs the user marked "keep" are exempt |

All thresholds are settings; auto-shelving can be turned off.

> As built (M4, D42): "Asleep" is Chromium's own freezing policy (`InfiniteTabsFreezing`), not discarding: it is count-based, with no time threshold, and the way back is per site (Settings › Background tabs: sites whose tabs are never frozen). Discarding for memory is not built.

> As built (M4): each tab keeps when it was last viewed (the moment another tab is chosen; saved with the session, migration `0014_tab_viewed.sql`; a tab saved before counts from its return). Stale: not viewed for 3 days (Settings › Tabs: a day, 3 days, a week, two weeks), dimmed in the sidebar; never the showing tab. Shelved: not viewed for 7 days (3, 7, 14 or 30 days, or never), closed onto the shelf by a check at the first page start after launch and then hourly (as pages start, like the history's expiry). Exempt: the showing tab, pinned tabs, and tabs the shelf would not keep (a burner's, any while the history is off, pages that are not web pages), which stay open. ponytail: the "keep" mark is not built; pinning a tab keeps it.

### Fewer tabs in the first place

- **Peek.** Shift+click a link to open it in an overlay over the current page. Escape dismisses it; Enter promotes it to a real tab. Most "open, glance, close" tabs never get created.

  > As built (M4, D52): Shift+click on a link opens it in a peek, a page over the tab with a margin around it (a twelfth of the width, a sixteenth of the height), in the tab's persona, with the keyboard. Esc closes it; **Ctrl+Enter** (not Enter, which belongs to the page's forms) or the peek's pane in the sidebar ("Open as tab") makes it a tab, after the rest of its opener's trail, showing. Choosing another tab closes it; a new peek replaces the old. A peek is in no tab list, history or session until kept.
- **Duplicates.** Opening a URL that is already open in the same persona offers "Switch to tab" instead.

  > As built (D162): a `window.open` that gives a size (`NEW_POPUP`), from a click, is not a tab: it opens in a small window of its own, with its opener, so sign-in with Google, Microsoft or Apple and payment popups can answer their page. Its title starts with the site; it closes itself, by its close button or with its Renegade window. Without a click it is a tab as before.

  > As built (M4): a link that asks for a new tab (a click with Ctrl or the middle button, `target="_blank"`, `window.open`) at a web address a tab of the same persona already shows, fragments aside, opens nothing at first: a pane in the sidebar says "Already open in a tab" with that tab's title, and offers **Switch to it**, **Open another** (the tab the link asked for, as it would have opened) and **Never mind**. A newer such link replaces the offer. The address bar's own "Switch to tab" rows were removed at the owner's request (D91); this pane, for links, stays.
- **Split view.** Two tabs side by side in one window, for the compare-two-pages case.

  > As built (M4): the address bar's commands "Split view with the last tab" and "End split view". The showing tab takes the left half of the page area and the tab viewed last before it the right half; both show. A click into either page makes it the showing tab (the address bar follows); nothing moves. Choosing a third tab puts it on the side that was showing. Closing either tab ends the split, and the other fills the page area. The two tabs carry a bar on their right edge in the sidebar. ⚠ After a split ends, the tab hidden may still count as visible to Chromium ([S6](../spikes/S6-shell-ui.md), "Split view").

### Sessions

A **session** is a named, saved set of tabs: a trail, a selection, or a whole window.

- **Save and close** in one click on any trail: the tabs go, the session stays.
- **Resume** reopens them lazily: tabs appear at once and load when first viewed.
- The current window is saved continuously, so a crash or a power cut loses nothing.
- Sessions keep each tab's persona.

> As built (M4): a trail's root has a "Save and close this trail" button (⤓) in the sidebar: the trail's tabs (pinned ones aside) become a session named after the trail, with each tab's address, title, persona and place in the tree (migration `0015_named_session.sql`), and close, not to the shelf. The sidebar's Sessions section lists them, newest first; a click reopens one at the end of the tabs, the first showing, the rest blank until first shown (each loads then), in its persona (the showing tab's if that persona is gone); the session stays until its × deletes it. The window's own tabs are saved as they change since M1 (`tabs`, `window`; a crash loses nothing). A burner's tabs are never saved in a session (nothing of a burner reaches the disk, and it is gone after a restart): a burner's trail has no ⤓, and its tabs stay open. (The summary came with M6, below; a selection or a window with D137, next.)

> As built (M10, owner's request 2026-11-28; D137): **a selection, a group or the whole window** as a session. With several tabs picked (Ctrl/Shift+click), the tab's menu has **Save as session and close**: the picked tabs become a session named after the first one's trail, and close; a group's menu has the same, named after the group. **Save all tabs as session** (any tab's menu, or the address bar's "Save all tabs as a session" command) saves every tab of the window, pinned ones too, as "All tabs · N", and leaves them open. Each saved tab keeps its persona, its place in the tree (a parent left out makes it a root), the name the user gave its trail and its group, name and colour (migration `0022_named_session_group.sql`); the ⤓ trail save keeps them too now. Resume opens the tabs at the end, lazily as before, each saved group a new group of its own; pinned tabs come back unpinned. A burner's tabs are left out of every save and stay open; a save of burners' tabs only saves nothing. "The window" is the window the menu or address bar was in (one window until D140's slices land).

> As built (D163, after the owner lost their open tabs on 2026-11-30): **Renegade always opens with the last session**; no setting turns that off. Closing the last window by any route (its × button, Alt+F4, the taskbar, Ctrl+Shift+W, its last tab) quits and keeps its tabs. Closing every window at once (the taskbar's "Close all windows") counts as closing the last: the tabs the windows are still closing come back. While a window closes, the closes are not saved, and the shell's own reports (`layout`, `shown`, `ready`, which come while it closes too) do not end that; only a user's key or click does, and only while tabs are left. Two safety nets in the store: a save that leaves the session with no tab keeps the session it replaced (`window_backup`, `tabs_backup`, migration `0027_session_backup.sql`), and a start that finds the saved session empty opens that one (`Store::session_to_restore`), so closing the last tab by hand brings it back too; and at each start, before the migrations, the whole `renegade.db` is copied to `<profile>/backups/renegade-<seconds>.db` (`VACUUM INTO`), the newest 3 kept. A failed copy is logged and the start goes on. ponytail: a save that drops many tabs but not all is saved as it is; the start's copies are the way back from that.

### Windows

Renegade can have several windows (D140, spike [S9](../spikes/S9-windows.md)). Each has its own tabs, trails, pinned tabs and showing tab; personas, Shield, the shelf, saved sessions, history and settings are shared.

- **No title bar.** The first row is the title bar, as in Edge: with tabs along the top, the tab strip; with tabs down the side, the top bar (back, forward, reload, the persona chip, the address bar), with the sidebar's brand row beside it. Its empty space drags the window and a double-click maximizes it; it ends with minimize, maximize (restore) and close. Resizing from the edges, Aero snap, Alt+Space and the taskbar's title work as with any window.
- **New window** is at the foot of the sidebar under New tab (on the strip, an icon after New tab), the same as **Ctrl+N**.
- **Ctrl+N** opens a new window with a new tab. **Ctrl+Shift+N** stays the burner tab: there is no burner window, and a burner tab moved to another window stays a burner.
- A tab's menu has **Move tab to new window** and **Move tab to window ›** (the other windows, by their showing tab's title). The tab moves as it is: no reload, same persona, same back list.
- **Drag a tab out** of the sidebar or the tab strip and drop it outside the window: it becomes a new window where it was dropped. Dropped on another Renegade window's sidebar or strip, it joins that window there.
- **Closing a window** that is not the last keeps it whole among the **recently closed windows** (D167): its tabs, trails, groups, layout and place. **Ctrl+Shift+T** opens again what closed last, the tab or the window; the sidebar's **Closed windows** section and the home page's Restore card list the windows with their tab count, and a click opens one where it was. Closing the last window quits, and everything comes back at the next start.
- **The session** keeps every window, with its place on the screen and its tabs. Burner tabs are never saved.
- **Each window its own layout (D165).** Tabs on top or down the side is the window's own: the **Tabs on top / Tabs on the left** button next to New window switches it; Settings › Tabs is the default for new windows. The sidebar's edge drags it between 180 and 480 DIP; a double-click goes back to the default. Both are saved with the window.
- **Monitors (D165).** Each window comes back on the monitor it was on, maximized if it was. If that monitor is gone, or its scale changed, the window comes back inside the monitor it overlaps most, else the primary, shrunk to fit; never off-screen.

> As built (M10, slice 2; D141, D142; `crates/renegade-app/src/browser/windows.rs`): Ctrl+N (rebindable, "New window") opens a window 32 DIP below and right of the one it came from (maximized if that one is), with a new tab as the showing tab's persona. The tab's menu has **Move tab to new window**, and under **Move tab to window** the other windows by their showing tab's title. A moved tab keeps its page, persona and back list; it leaves its trail (its children move up, as when it closes), goes to the end of the other window (a pinned tab to the end of its pinned row) and shows there, and that window comes to the front. A window left with no tab closes. Each window has its own tabs, trails, pinned tabs, showing tab, split, peek, address bar list and full screen; a tab an extension opens goes to the window the user is in. Closing a window that is not the last closes its tabs as if by hand: they go to the shelf (until D167, below). The session is every window, in the order they were opened, with its place and its tabs (migration `0023_windows.sql`); a window holding only burner tabs is not saved. Not yet: the address bar's open-tab rows and triage cover only the window they are in.

> As built (M10, slice 3; D143): a tab dragged out of the sidebar or the strip and let go outside the window goes, as it is, to the Renegade window under the pointer, at the end of its tabs (anywhere on that window, not only its sidebar), and that window comes to the front. Over no window of Renegade's (the desktop, another program) it becomes a new window there, the size of the one it left, its corner 48 DIP up and left of the pointer; Windows keeps the window on the screen. Its window's last tab dragged out moves the window, in effect: the new window opens and the empty one closes. A drop on the window's own edge changes nothing. Not yet: a place among the other window's tabs (it goes to the end), and a picture of the tab following the pointer outside the window.

> As built (polish round 2; D160): the window is frameless (`WindowDelegate::IsFrameless`). The shell marks its title bar with `-webkit-app-region: drag` (the strip, else the top bar, and the sidebar's brand row), everything that takes a click cut out with `no-drag`; the engine hands the regions to the window. The window's three buttons are the shell's, 46 DIP wide at the end of that row, sent to the engine as `windowButton` (`Engine::window_button`); the middle one shows restore while the app's state says the window is maximized. While not maximized the page keeps a 4 DIP margin from the window's edge, so the edge resizes the window rather than reaching the page's own native window. Not built: Windows 11's snap layouts on hovering maximize (they need the hit test to answer `HTMAXBUTTON`; Win+Z opens them), and "New window as" a persona.

### Spaces

**Spaces** (D171) are named sets of tabs a window switches between: work, home, a project. Each has a **name**, an **emoji or symbol**, a **colour** and, if the user wants, a **persona**: new tabs in the space open as that persona, with its logins and cookie jar. Without one the space is only for order and looks, and new tabs open as the showing tab's persona, as always. Nothing technical changes: a space is an organisation feature.

- **One space a window, one window a space.** A window always shows exactly one space; two windows never show the same one. Switching a window to a space another window shows brings that window to the front instead.
- **Switching** keeps the current set as it is (its tabs, trails, groups, pinned tabs and the tab that showed), and puts the chosen space's tabs in the window. Spaces not shown are **parked**: their tabs wait as saved tabs and load only once shown, as restored tabs do; nothing of a parked space runs. A burner's tabs are never kept (as in the session): switching away closes them.
- **The row.** At the foot of the sidebar: a shelf button (opens the sidebar's Shelf), one round button per space, the symbol on its colour (the window's lit, the others dimmed, a dashed ring on one another window shows), then **+**. With tabs along the top the row starts the tab strip, smaller, without the shelf button. A click switches; a right-click opens the space's menu: **Edit**, **Move up / down** (left / right on the strip), **Delete**.
- **+ and Edit** open a pane in the sidebar: name, symbol (quick picks from the persona editor's set; any emoji with Win + . in the field), one of the twelve group colours, and the persona (or none).
- **Delete** puts the space's web tabs on the shelf, in one trail named after the space; nothing is dropped silently. The last space cannot be deleted, nor one another window shows. Deleting the window's own space first switches it to an empty space no window shows, else to a new one.
- **Keys:** **Alt+1** to **Alt+9** switch to the space at that place in the row, rebindable in Settings › Shortcuts ("Space 1" … "Space 9"). Ctrl+1 to 9 stay the tabs'; Ctrl+Alt is AltGr on many keyboards, which types characters with the digits.
- **New windows** (Ctrl+N, a tab moved or dragged to a new window) show an empty space no window shows (no tab but new tab pages), else a new space named "Space N". A window that is closed parks its space with its tabs; reopening the window (Ctrl+Shift+T, Closed windows) shows that space again as it is now, or brings forward the window that shows it.
- **Saved sessions** stay as they are; the sidebar's Sessions list has **+ Open as a new space** on each, which makes a space named after it with its tabs, shown in the window.
- **Coming in:** the tabs open before spaces became the first space, **Main**; each other window gets a space of its own.

> As built (D171; `crates/renegade-app/src/browser/spaces.rs`, migration `0031_space.sql`): the spaces are the `space` table (order, name, symbol, colour, persona), rewritten whole on every change. Their tabs travel with the session through the same save as the windows (D163): a parked space is a session entry with `parked` set and no window, its tabs in `tabs` as a window's are; each window row says which space it shows (`window.space`). A start that finds the windows empty opens the backup even while parked spaces hold tabs: only the windows count. A switch saves the leaving set from the window's own state (the same as the session's), creates the new tabs lazily first, then closes the old views without the shelf or the site's rules for closing (the tabs are parked, not closed). A start gives a space to every window and parked set that has none, or whose space is unknown or claimed twice. Not built: dragging a space to reorder it, dragging a tab onto a space, a space's own pinned tabs across spaces, and per-space history.

### Triage

When the tab count passes a threshold (default 25), or on demand, the sidebar offers a **triage sheet**: a short list of proposals, each applied with one click.

Without AI:

| Proposal | Basis |
|---|---|
| "Close 6 duplicates" | Same URL, same persona |
| "Shelve 14 tabs you haven't looked at in a week" | Age |
| "Group 9 tabs from github.com/…" | Same destination or site, not already one trail |
| "Save 'trip planning' and close it" | A trail untouched for days |

With AI:

- Tabs are embedded (title, URL, a short gist) and clustered by topic, across trails and sites. Proposals become "Group these 11 tabs: *comparing laptop GPUs*", with a model-written name.
- Saved sessions get a one-line "where you left off".
- With a cloud provider, tab titles and URLs leave the machine, so this needs its own consent ([ai.md](ai.md)).

Triage only proposes. Nothing is closed or moved without a click, and every action has an undo.

> As built (M4, without AI; `crates/renegade-app/src/triage.rs`): the sheet shows in the sidebar from 25 tabs, or when the address bar's "Triage tabs" command asks for it, until its × puts it away. Put away, it does not come back by itself until it has a proposal of a kind it did not have then (D159; for this run); the command always shows it. Proposals: **Close N duplicates** (the same address, fragments aside, in the same persona; of each, the tab viewed last stays; closed, not to the shelf); **Shelve N tabs you haven't looked at in a week** (web pages, while the shelf keeps anything: not with the history off); **Group N tabs from <place>** (three tabs or more of one place, renegade-nav's destination name or else the site, in more than one trail: moved, each with the tabs under it, to the end of the first one's trail); **Save '<name>' and close it** (a trail of two tabs or more none of which was viewed for the stale days, Settings › Tabs). Never touched: the showing tab and pinned ones; a burner's tabs are never shelved or saved. The proposal applied last can be undone from the sheet: closed tabs open again, shelved ones come back from the shelf, a group's tabs go back to their places, a saved trail reopens and its session goes.

> As built (M6, with AI; D83; `triage.rs`, `crates/renegade-app/src/ai.rs`, `renegade_ai::Index::topics`): while the sheet shows and AI has an `embed` model, the open tabs (no burner's) the index lacks are embedded by title and address, 32 a job, as background work; a tab whose page the history keeps has its vector saved with the history's, any other's stays in memory for the run. Tabs share a topic when their vectors are alike (each joins the first topic whose mean it is 0.7 or more similar to). Three tabs of one topic or more, in more than one trail, are proposed ahead of the groups by place, whose tabs they then are not: **Group these N tabs: *name***, the name from the `fast` model (two to five words, asked once for each set of tabs), "on one topic" until it comes or if it does not. Applied, it is a group: the tabs move under the first, and its trail takes the name if the user gave it none; the undo takes the name back too. Since D136 it is a manual group named after the topic. A trail saved as a session (the ⤓ button or the proposal) is summed up by the `think` model in one line, "where you left off", shown under the session's name in the sidebar (migration `0020_session_summary.sql`). With a cloud provider, nothing is sent without the consent for tab titles (Settings › AI); without it, at the cap or on a model error, triage's AI stops for the run, and the sheet is the one without AI. The model's answers are one line of text: past a reasoning block, its first line, quotes and markdown trimmed, control characters dropped, at most 48 characters for a name and 120 for a summary, shown as text. Not yet: the gist of each page (the page agent and the page-content consent), summaries for sessions saved before AI was set up.

### Find anything

Ctrl+K (and the address bar itself) searches open tabs, the shelf, sessions, bookmarks and history in one list. With AI, by meaning as well as by words.

> As built (M4, without AI): Ctrl+K moves the keyboard to the address bar, as Ctrl+L does; its list has the history's and open tabs' rows, then bookmarks (address, title or folder has every word typed; picked, the showing tab goes there as a `chosen` visit), then shelved tabs, then saved sessions (the session's name, or an address or title of one of its tabs, has every word typed; picked, the session reopens), then commands.

### Bookmarks

> As built (M4, part one): the star next to the address bar, or Ctrl+D, bookmarks the showing web page or deletes its bookmark (table `bookmark`: url, title, folder, added; migration `0017_bookmark.sql`). Bookmarks belong to no persona: one opens in the showing tab. Never in a burner. Settings › Bookmarks lists them, newest first, each with a Delete button. There is no bookmarks bar ([experience.md](experience.md)). Not yet: editing a bookmark's title or folder.

> Import (M4, part two; `crates/renegade-app/src/import.rs`): Settings › Bookmarks lists the browsers found on this computer, each by its default profile: Chrome, Edge, Brave, Vivaldi and Chromium (`%LOCALAPPDATA%`, the `Bookmarks` JSON and the `History` database), and Firefox (`%APPDATA%`, the profile whose `places.sqlite` changed last). Databases are read from a copy in the temp folder, deleted afterwards; when the copy fails (the browser holds the file), the reply says to close that browser. Bookmarks keep their folders and dates; one whose address is bookmarked already is skipped. The history comes for the days Renegade keeps it (all of it for "ever"), the latest 10,000 pages, none while the history is off: each page is one `link` visit of 30 seconds at its last visit there, in the first persona, its habit decayed from then (`History::imported`). It runs while Settings waits for the reply.

> Import, everything (D156): every profile is a source, not only the default one: Chromium's from `User Data/Local State` (`profile.info_cache`, each with a `Bookmarks` or `History` file; named "Microsoft Edge (Work)" when a browser has several), every Firefox profile with a `places.sqlite`, the one used last first. Settings › Import (its own section, found by Settings search, since D157), the new tab page's import card, and the welcome page's screen 4 pick a profile, the kinds (open tabs, bookmarks, history, sign-ins, passwords, all ticked) and the persona ("Into"; the first by default, never a burner), or run **Import everything**: every kind from every profile. Only that click starts one. Each kind runs on its own; what fails is a line in the reply's `notes`, shown under the profile's counts. **Open tabs** are the browser's last session (the one open now, while it runs): Chromium's newest `Sessions/Session_*` (SNSS: a 16-bit size, a command id and its payload; tab window, index, pickled navigation, selected navigation, pinned, closed tab and closed window replayed; a pruned navigation list keeps old entries, harmless since the selected one counts), Firefox's `sessionstore-backups/recovery.jsonlz4` or `sessionstore.jsonlz4` (`mozLz40 `, the size, an LZ4 block; at most 256 MB), each tab's current entry, hidden tabs left out. Each window becomes a saved session, "Tabs from Firefox" (", window 2" when there are several), its tabs in the chosen persona, pinned kept; the session list reopens them. Run again, a window whose session would repeat a kept one (same name, same addresses and persona in order) is not kept twice; at start, a "Tabs from …" session that repeats an earlier one exactly is deleted, which cleans up the copies imports made before (D161). Web pages only. The history goes into the chosen persona too. Sign-ins and passwords: [site-data-and-vault.md](site-data-and-vault.md#import-export-health).

---

> As built (D167; `crates/renegade-app/src/browser/windows.rs`): when a window that is not the last begins to close, the engine says so (`EngineEvent::WindowClosing`, before its tabs close) and the app keeps the window as the session would save it: tabs with their trails, pins, groups (folded or not) and scroll, the showing tab, its bounds and monitor, its tab layout and sidebar width; burner tabs and the welcome page are left out, as in the session. Its tabs then close without going to the shelf. Once the window has closed it is the newest of the recently closed windows (`closed_window`, `closed_tabs`, migration `0030_closed_window.sql`), the last 10 kept; a window with no tab left to keep is not kept, nor anything while the history is off, and they expire with the history's keeping period as the shelf does. **Ctrl+Shift+T** (rebindable, "Reopen the closed tab or window") opens the newest of the shelf's newest tab and the newest closed window; again and again, back through both. The sidebar's **Closed windows** section (folded, above the Shelf) and the home page's **Recently closed** list (windows first, then tabs) show each window by its showing tab's title and its tab count; a click opens it. A window opens again as at a start: where it was, on its monitor if that is still there (D165), its tabs loading as they are viewed, in front; it leaves the list. If a page cancels the close ("Leave site?") and the user acts in the window, the window is not kept; ponytail: the tabs it closed before the page asked are gone, as with the last window (D163). Not built: a list of closed windows in a menu with tabs along the top beyond the home page's card.

## Data

| Table | Columns |
|---|---|
| `url` | id, url, title, host, destination_id, gist |
| `destination` | id, prefix, name, site |
| `visit` | id, url_id, ts, kind, dwell_ms, persona_id |
| `pick` | prefix, destination_id, score, last_ts |
| `demote` | prefix, destination_id, count |
| `tab` | id, window_id, parent_id, trail_id, url, title, persona_id, state, pinned, keep, last_viewed, nav_state (blob) |

As built for the tabs (M1, then M3, M4 and M10): `tabs` (position, url, title, active, persona, parent, pinned, trail, last_viewed, window), one row per open tab in order; `parent` is the position of the tab's parent, `trail` the name the user gave the trail a root starts, `window` the place of its window in `window` (position, x, y, width, height, maximized: one row per window, D141), `active` the showing tab of each window; each row also carries its group (`group_id`, `group_name`, `group_colour`, D136) and whether that group is folded (`group_folded`, D164). The trail is its root, so it has no id of its own.
| `trail` | id, name, named_by (auto / user / ai), created |
| `shelf` | tab snapshot + shelved_at, expires_at. As built: id, url, title, persona, trail (its name), shelved_at; expiry from the history's period |
| `session` | id, name, summary, created; `session_tab` rows. As built: `named_session` (id, name, created, summary) and `named_session_tab` (session_id, position, url, title, persona, parent); the summary since M6 (`0020_session_summary.sql`), empty without AI; each tab's trail name and group (id, name, colour) since D137 (`0022_named_session_group.sql`) |
| `closed_window`, `closed_tabs` | D167, `0030_closed_window.sql`: the recently closed windows, the columns of `window` and `tabs`; `position` and `window` are the place in the list (0 the newest, at most 10), and each closed tab has its window's `closed_at` |
| `favicon` | host, site, png (D159, `0026_favicon.sql`): the last icon each host's pages showed |
| `embedding` | see [ai.md](ai.md) |

Habit is computed from `visit` rows with a cached per-destination value refreshed incrementally; the address bar never scans visits while the user types.

As built (M4, migration `0005_history.sql`): `destination` keeps its habit as it stood at `habit_ts`, and `visits`, the visits that counted (the one-off rule); a visit's part is added, and the sum decayed to that moment, as each visit ends, so the habit at any time is the kept one decayed further. At start the habits are added up again from the visits kept (the store's `habit` is what was last written, not trusted), and what each counted visit gave stays in memory, so that an expired visit's part can be taken out again. `url` has no `host` (it is in the URL) and no `gist` yet (M6); `visit` has its `persona` (migration `0010_visit_persona.sql`). Times are milliseconds since 1970. The address bar's ranking keeps destinations and pages in memory (`renegade_nav::History`), not visits.

## Acceptance

Ranking is pure logic and is tested with fixtures, no engine:

- **`diskvibe`**: history with 200 visits over 60 days to a repository whose path contains `diskvibe`, and one 3-second visit yesterday to another site whose URL contains `diskvibe`. Query `diskvibe` → the repository is row one. The one-off, if shown, is below it. Query `disk` → same.
- A destination typed and picked twice for prefix `gi` is row one for `gi` over a destination with higher raw habit.
- A one-off visit is never inline-completed.
- Skipping row one three times for a prefix demotes it.
- Visits to forty URLs under one repository rank as one destination, not forty rows.
- Results for a 100,000-visit fixture return in under 10 ms.
- No sponsored or trending entry survives the suggestion filter fixture.

Tabs:

- Closing and restoring a tab returns it to its trail with scroll position and persona.
- A tab untouched past the thresholds sleeps, goes stale, then is shelved; a pinned tab is not.
- Killing the process and restarting restores the window exactly.
- Closing a second window keeps it among the recently closed, not on the shelf; Ctrl+Shift+T opens the window or tab closed last, then the one before (D167; `a_closed_window_is_kept_and_ctrl_shift_t_reopens_what_closed_last`, the store's `closed_windows_are_kept_newest_first_up_to_the_cap`).
- Spaces (D171): the open tabs are the first space, Main; switching parks a window's tabs and brings the other space's back, only the showing one loading; Alt+1 switches; a deleted space's tabs go to the shelf; the last space stays (`a_window_switches_spaces_keeping_each_ones_tabs`). A closed window's space stays parked with its tabs; Ctrl+N takes an empty space before making one; a space another window shows brings that window forward (`a_closed_windows_space_stays_parked_and_new_windows_take_an_empty_one`). A start gives every window and parked set a space of its own (`a_start_gives_every_window_and_parked_set_a_space_of_its_own`). The store keeps parked spaces beside the windows and the backup counts only the windows (`parked_spaces_come_back_with_their_tabs_beside_the_windows`, `spaces_are_kept_in_order_and_replaced`).
- Non-AI triage on a 60-tab fixture proposes duplicates, stale tabs and same-destination groups; each proposal applies and undoes cleanly.

### Where the acceptance stands (end of M4)

"Hand check" means the item is built and tested without the engine, and waits for the owner's check in the debug build at the end of M4.

| Item | Status | Evidence |
|---|---|---|
| `diskvibe`: the repository is row one for `diskvibe` and `disk`, the one-off below it | ✔ | `diskvibe` (renegade-nav) |
| A destination picked twice for `gi` beats one with more raw habit | ✔ | `a_learned_pick_beats_more_raw_habit` |
| A one-off visit is never completed inline | ✔ | `a_one_off_is_never_completed_inline` |
| Skipping row one three times demotes it | ✔ | `skipping_row_one_three_times_demotes_it` |
| Forty URLs under one repository are one destination | ✔ | `pages_group_into_destinations`; `the_list_has_the_best_destination_then_two_a_site_then_open_tabs` |
| A 100,000-visit fixture ranks in under 10 ms | ✔ | `a_hundred_thousand_visits_rank_in_under_ten_milliseconds` |
| No sponsored or trending entry survives the suggestion filter | ✔ | `no_sponsored_or_trending_entry_survives_the_filter` (renegade-shield); `commands_and_search_suggestions_come_after_the_places` |
| A closed tab comes back to its trail with its persona and scroll position | ✔ in part | Trail and persona: `a_closed_tab_goes_to_the_shelf_and_comes_back_in_its_trail`; scroll position (D147): `a_restored_tab_goes_back_to_where_it_was_scrolled_once`, the agent's scroll in the owner's hand check. **Not** its back and forward: CEF cannot set a tab's navigation entries (D51) |
| A tab untouched past the thresholds sleeps, goes stale, then is shelved; a pinned tab is not | ✔ in part, hand check | Stale and shelved, pinned kept: `tabs_not_viewed_for_days_are_dimmed_then_shelved`. Sleeping is M1's background-tab freezing (D42), engine-side: hand check |
| Killing the process and restarting restores the window exactly | Hand check | The window and tabs are saved as they change (M1): `saved_tabs_come_back_then_the_command_line_and_the_window_where_it_was`. A forced kill in the debug build is the owner's check |
| Non-AI triage on 60 tabs proposes duplicates, stale tabs and groups; each applies and undoes | ✔ | `sixty_tabs_get_duplicates_stale_groups_and_a_trail_to_save`, `what_triage_never_touches`, `triage_proposals_apply_and_undo` (PR 104) |

Also built in M4 and covered by tests, with no acceptance item of their own: sessions (`a_trail_saved_and_closed_comes_back_as_a_session_lazily`, and burners never saved: `a_burners_trail_is_never_saved_as_a_session_nor_shelved`), find anything (Ctrl+K, PR 107), bookmarks and import (PR 112, 113), split view and peek (live in PR 91 and 92). Open: in split view, a tab hidden after the split ends still reports `visibilityState` "visible" (⚠ in S6, given to M1).
