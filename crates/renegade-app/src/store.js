// The page agent's part for the Chrome Web Store (docs/specs/extensions.md, D93). Chromium
// gives the store's pages `chrome.webstorePrivate`, and the store's Add to Chrome calls it: that
// is Chrome's own installer, which Renegade's engine refuses ("installation is not enabled").
// Here the call asks Renegade instead (`store.install`, the extension's id), which checks the
// package and asks the user as for any listing, and tells the store the user said no, so its
// button comes back. No other page has `webstorePrivate`, so nothing names the site.
(function (send) {
  'use strict';
  const ask = (details, done) => {
    send(JSON.stringify({ t: 'store.install', id: String(details && details.id) }));
    if (typeof done === 'function') return done('user_cancelled');
    return Promise.resolve('user_cancelled');
  };
  // Chromium adds `webstorePrivate` just after the agent runs, before the page's scripts: so
  // in a microtask, and again once the document is parsed.
  function patch() {
    const store = window.chrome && chrome.webstorePrivate;
    if (!store || store.beginInstallWithManifest3 === ask) return;
    for (const name of ['beginInstallWithManifest3', 'install']) {
      try {
        Object.defineProperty(store, name, { value: ask });
      } catch {
        // Not ours to change: Chrome's own question shows, as before.
      }
    }
  }
  queueMicrotask(patch);
  document.addEventListener('DOMContentLoaded', patch, { once: true });
})
