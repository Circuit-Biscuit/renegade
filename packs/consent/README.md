# consent pack (seed copy)

Cookie Monster's rules and tables (docs/specs/shield.md, "Cookie Monster"; ARCHITECTURE §11). The seed copy built into the app. The pack itself, and its new versions, are in the packs repository (`Circuit-Biscuit/renegade-packs`, docs/specs/updater.md, Packs): change both.

| File | What | From |
|---|---|---|
| `autoconsent.js` | The engine that drives consent platforms' own opt-out paths, finds cookie banners no rule names by their buttons (its heuristics), and hides what cannot be refused (its cosmetic rules). Run by Shield's page agent in the page's world, never asked to accept | DuckDuckGo's [autoconsent](https://github.com/duckduckgo/autoconsent) 18.1.0, `dist/autoconsent.cjs.js`, MPL-2.0, unchanged but for a first line naming its source |
| `rules.json` | autoconsent's rules for 1,483 consent platforms and sites, in its compact format | The same release, `rules/compact-rules.json`, MPL-2.0, unchanged |
| `consent.json` | Renegade's own tables: consent frames the rules do not name, and the words of a cookie banner, for the last resort that hides a banner no rule handled | Written for Renegade |

To update autoconsent: `npm pack @duckduckgo/autoconsent@<version>` (a release at least two weeks old), then take `dist/autoconsent.cjs.js` (with the first line above) and `rules/compact-rules.json` from it, and change the version here and in docs/specs/shield.md. The Mozilla Public License 2.0 covers these two files; the source of every release is at the link above.

## Licence

`autoconsent.js` and `rules.json` are DuckDuckGo's autoconsent, MPL-2.0, unchanged: its source is the release named above (https://github.com/duckduckgo/autoconsent). `consent.json` is Renegade's, AGPL-3.0-or-later.
