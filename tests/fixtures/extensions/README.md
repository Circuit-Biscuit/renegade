# Extension fixtures

- `probe/`: a Manifest V3 extension with a content script (marks every page's `<html>` with
  `data-renegade-probe="seen N"`), a service worker that counts the pages in `chrome.storage`
  (so one count per persona), and a toolbar popup that shows the count. Load it with
  Settings › Extensions › Load unpacked (developer mode), or let the tests in
  `crates/renegade-app/src/extensions.rs` zip and sign it as a `.crx` with a throwaway key.
- `store/updatecheck.xml`: the Chrome Web Store update service's answer to one request (recorded 2026-11): one extension with an update, one already current, one the store does not know. The tests in `crates/renegade-app/src/extensions.rs` rename the first to their own extension.
- `shield-first/`: the check that Shield runs before extensions (extensions.md, order of
  authority; D100). `extension/` allows `ad.doubleclick.net` with a `declarativeNetRequest`
  `allow` rule and redirects two local addresses, one to it and one to `example.org`; its
  service worker fetches the same addresses, observes `ad.doubleclick.net` with `webRequest`, and
  tries a blocking `webRequest` redirect to it. `page.html` fetches them from a page, plus a server
  redirect to each; `server.py` (port 47817) serves it and prints what both report. Recorded
  2026-11 on Chromium 156 (`ad.doubleclick.net` itself answers 200 outside Renegade):

  | Request | From the page | From the extension's worker |
  |---|---|---|
  | `ad.doubleclick.net`, which the extension allows | refused | refused |
  | the extension's redirect to `ad.doubleclick.net` | refused | refused |
  | a server's redirect to `ad.doubleclick.net` | refused | |
  | the extension's redirect to `example.org` | loaded (the redirect happened) | loaded |
  | a server's redirect to `example.org` | loaded | |
  | `example.org` | loaded | loaded |
  | a blocking `webRequest` redirect to `ad.doubleclick.net` | | not redirected: the listener is accepted, its answer ignored (Manifest V3 outside a policy install) |

  The extension's `webRequest` observer never saw a request Shield refused at once; it did see
  the redirected ones (the new address), which Shield then refused.

  To run it again: start `server.py`, start Renegade once with `--profile=<folder>`, put
  `extension/` in `extensions.installed` (or Load unpacked, developer mode), and open
  `http://127.0.0.1:47817/page.html`. Use a fresh copy of the folder after changing the
  extension: an unpacked worker keeps its first script.
