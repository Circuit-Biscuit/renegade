# Third-party notices

Renegade is free software under the GNU Affero General Public License, version 3 or later ([LICENSE](LICENSE)). Its source, and the source of everything below that Renegade ships, is at https://github.com/Circuit-Biscuit/renegade. It is built with, ships, or downloads the work of others, under their own licences. This file names them. In the app it is About › Licences (`renegade://licences`). A release carries it beside `renegade.exe`, together with `CREDITS.html` (Chromium's credits) and `third-party-rust.txt` (the Rust crates' licences, written by `scripts/notices.py`).

## Shipped with the app

| Component | What Renegade uses it for | Licence | Where its notice is |
|---|---|---|---|
| Chromium, through the Chromium Embedded Framework (CEF) | The web engine | BSD-3-Clause (Chromium, CEF), with the licences of Chromium's own third-party code | `CREDITS.html` beside `renegade.exe`; `renegade://licences/chromium` |
| Rust crates (about 220) | The app itself | MIT, Apache-2.0, BSD, ISC, Zlib, MPL-2.0, Unicode-3.0 and others, crate by crate | `third-party-rust.txt` beside `renegade.exe`; `renegade://licences/rust` |
| uBlock Origin's scriptlets and stand-ins, 1.77.0 (`packs/shield-core/scriptlets.json`, `stand-ins.json`) | Layer 3's scriptlets and the harmless answers to blocked requests | GPL-3.0 (Raymond Hill and contributors, https://github.com/gorhill/uBlock); combined with AGPL-3.0 code as GPL-3.0 §13 allows | [packs/shield-core/README.md](packs/shield-core/README.md) |
| DuckDuckGo's autoconsent 18.1.0 and its rules (`packs/consent/autoconsent.js`, `rules.json`) | Refusing cookie banners | MPL-2.0 (DuckDuckGo, https://github.com/duckduckgo/autoconsent), unchanged | [packs/consent/README.md](packs/consent/README.md) |
| Bergamot's JavaScript glue (`packs/translate/bergamot-translator.js`) | Page translation on this computer | MPL-2.0 (Mozilla, the Bergamot project) | [packs/translate/README.md](packs/translate/README.md) |
| Chromium's CRLSet (`packs/crlset/crl-set.b64`) | Certificate revocation | BSD-style, as published with the component | [packs/crlset/LICENSE](packs/crlset/LICENSE) |

Fonts: none are shipped. Renegade's pages use the system's own (Segoe UI). Icons: Renegade's own (`ui/logo.svg` and the inline icons of its pages), and Unicode symbols drawn by the system's fonts.

## Downloaded by the app, from their publishers

Renegade fetches these on the user's computer, from the addresses the packs name ([ARCHITECTURE §12](docs/ARCHITECTURE.md#12-what-renegade-itself-sends-over-the-network)). Renegade does not redistribute them; their publishers' terms apply.

| Component | Licence or terms | Default |
|---|---|---|
| EasyList, EasyPrivacy (The EasyList authors, https://easylist.to) | GPL-3.0 or CC BY-SA 3.0, at the user's choice | On |
| uBlock filters: main, Privacy, Badware risks, Quick fixes, Unbreak (https://github.com/uBlockOrigin/uAssets) | GPL-3.0 | On |
| Peter Lowe's ad and tracking server list (https://pgl.yoyo.org/adservers/) | No licence stated; the author invites combining it with other lists | On |
| StevenBlack's unified hosts (https://github.com/StevenBlack/hosts) | MIT for the project; some of the lists it merges have their own terms (CC BY-NC-SA 4.0, CC BY-SA 4.0, non-commercial with attribution) | On |
| AdGuard Base and Tracking Protection (https://github.com/AdguardTeam/AdguardFilters) | GPL-3.0 | Off |
| OISD big (https://oisd.nl) | GPL-3.0 | Off |
| HaGeZi Multi PRO (https://github.com/hagezi/dns-blocklists) | GPL-3.0 | Off |
| SponsorBlock's segments (https://sponsor.ajay.app) | CC BY-NC-SA 4.0. Uses SponsorBlock data from https://sponsor.ajay.app/ | On, YouTube only |
| Bergamot's engine (wasm) and Firefox's translation models: Mozilla's files, unchanged, from Renegade's copy on the packs repository's `translate-models-<date>` release, with their `LICENSE` and `NOTICE.md` (D178) | MPL-2.0 (Mozilla; https://github.com/mozilla/firefox-translations-models) | When a page is first translated on this computer |
| Ollama and the models the user picks (https://ollama.com) | MIT for Ollama; each model under its own licence, shown by Ollama | Only when the user sets up the AI |
| Chrome extensions the user installs | Each extension's own | Only when installed |
