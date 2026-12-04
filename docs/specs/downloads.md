# Downloads

The downloads of the last 90 days, kept on this computer, with this run's progress, on a page of
their own (D172).

## What it does

- **Saving.** The engine saves every download in the user's Downloads folder under a safe,
  unique name, and asks where only for "Save link as" (S6, `renegade-engine-cef/src/downloads.rs`).
  Finished files keep Chrome's mark of the web. Nothing here changed that.
- **The list.** Every download is recorded in the store (`download` table, migration 0032): its
  address, file name, path, size, MIME type, the site of the page it came from, the persona, when
  it began and ended, and its state: in progress, done, failed, cancelled or removed. A row is
  written when the download starts and when its state, name or place changes, not on every
  progress report. At each start, rows begun more than 90 days ago are deleted, and a row the
  last run left in progress is failed (a download does not outlive the run). Pruning never touches
  the file.
- **Burners.** A burner's downloads are listed while the burner lives, marked "burner", and are
  never written; they leave the list when the burner closes. The files stay in the Downloads
  folder, like any other.
- **The page.** `renegade://downloads/`, opened by Ctrl+J (rebindable, Settings › Shortcuts) or
  the toolbar's downloads button, in the tab that already shows it if there is one. Downloads
  are grouped by the day they began (Today, Yesterday, then the date), newest first, and found by
  name or site as you type.
- **A row:** the file's type as a badge (its extension, else its MIME type's kind), its name, its
  state or size and its site; while it runs, a bar, the bytes so far, the speed and the time
  left. Its actions:
  - Open (also a double-click) and Show in folder (Explorer with the file selected). A finished
    `.crx` opens Settings › Extensions' install question (D93), never Windows' handler.
  - Pause, Resume and Cancel while it runs. Chrome keeps the partial file and asks the server
    for the rest on resume; a server that cannot answer a range request starts it over.
  - Retry after a failure or a cancel: the same address downloaded again from its own tab, else
    a tab of its persona, else the showing tab; the new download takes the old row's place.
  - Copy link, and Remove from list (×), which marks the row removed and keeps the file.
  - A finished file that is no longer where it was saved shows as **Deleted** (checked each time
    the page shows) and offers only Copy link and Remove.
- **Clear…** in the page's heading: older than a day, a week or 30 days, or everything. A download
  that runs is never cleared. The files stay.
- **The toolbar button** (an arrow into a tray, after the zoom indicator) shows from this run's
  first download. While something downloads, a ring around it fills with the share of bytes that
  arrived (a turning ring while a size is not known); its tooltip and name say how many run and
  the percentage. A screen reader hears the newest download finish or fail.
- **Settings › History and bookmarks** says the downloads list keeps 90 days and where to clear it.

## As built

- The page polls `rpc/list` every second while something downloads and every three seconds while
  it shows, as Settings polls its lists. Rows are kept and updated in place, so a button keeps the
  keyboard through a refresh. ponytail: a push from the app if polling ever costs.
- The whole 90 days go to the page in one reply. ponytail: fine for thousands of rows; page it if
  someone downloads more.
- The page's commands are `list` (`check` looks for missing files), `act` (`id`, `action`: open,
  show, pause, resume, cancel, retry, remove) and `clear` (`days`, or none for everything). Only
  the page itself may ask (`from_own_page`).
- The engine reports the tab, address, MIME type, speed and pause state with every change
  (`renegade_engine::Download`), pauses and resumes (`DownloadAction::Pause`, `Resume`), opens or
  reveals a file by its path (`Engine::open_download`, so last month's downloads open too), and
  starts a download from a tab (`Engine::start_download`, CEF's `BrowserHost::start_download`).
- The old list at the bottom of the sidebar is gone: the button and the page replace it.

## Not built

- **Dragging a file out** of the page to Explorer or another app. A `renegade://` page has no
  clean way to hand Windows a file: Chrome's `DownloadURL` drag format would download a
  `file://` address again, which is not confirmed to work from a non-file origin and is not
  what the user expects. A clean drag would need the engine to start a native Windows drag with
  the file; not tried. Revisit with a spike (rule 12).
- The file's own Windows icon (`SHGetFileInfo`): the type badge stands in for it.
- A download's persona on its row (the site says where it came from).

## Acceptance

- [x] A download is in the list as it starts, with its site; after a restart it is still there,
  done, failed or cancelled as it ended, and one that ran is failed (store and browser tests).
- [x] Rows older than 90 days are gone at start; their files are untouched (store test).
- [x] Open, Show in folder, Pause, Resume, Cancel, Retry and Remove act only when the state allows
  (browser test); Remove keeps the row as removed and the file.
- [x] A burner's downloads are never written and leave the list with the burner (unit test).
- [x] Clear keeps a running download (store and unit tests).
- [x] Ctrl+J opens the page once, then switches to it (browser test).
- [ ] In the running app: the ring fills while a download runs (`renegade://test/` has a slow
  file), the page groups by day and finds by name or site, Pause and Resume continue the file,
  Retry downloads again, a file deleted in Explorer shows as Deleted, Copy link copies
  (tests/hand-check.md).
