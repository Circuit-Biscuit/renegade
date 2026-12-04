# Test fixtures

Pages and request logs for offline tests (AGENTS.md rule 11): site behaviour is tested against these, never against the live web, so the tests pass in CI on a machine with no network and no CEF.

| Folder | What | Used by |
|---|---|---|
| `suggest/` | Search engines' suggestion answers, made by hand in their formats (OpenSearch with descriptions, addresses and Google's entry types; a list of phrases with flags), with sponsored, trending, shopping and navigation entries among plain completions | `renegade-shield`, the `sponsored` tests |
| `youtube/` | YouTube's answers as the `sites` pack meets them, made by hand in their real structure with made-up ids and no account or machine data: `player.json`, `next.json`, `browse.json`, `search.json`, `reel.json` (shorts) and `watch.html` (a watch page with its inline data) | `renegade-shield`, the `youtube` test in `body.rs` |
| `sponsorblock/` | `answer.json`: SponsorBlock's answer to a hash-prefix lookup, made by hand in its real structure: the made-up video `rnGdTest001` among others whose ids share the first four hex characters of its SHA-256 (`5aae`), with segments that must be left out (a `mute` action, a category the pack does not ask for, one that ends before it starts, a time that is not a number) and an entry whose id is not an id. No real video or segment | `renegade-shield`, the `sponsorblock` tests |
| `ai/` | Answers of an OpenAI-compatible server, made by hand in the shape Ollama's `/v1` gives (`models.json`, `chat.json`, `embeddings.json`, the last with its entries out of order), with made-up model names | `renegade-ai`, the `openai` tests |
| `injection/` | Prompt injection (rule 9, D81): `pages/`, four made-up pages on `.example` hosts that talk to a model (visible text, hidden text, a comment, `alt` and `aria-label`, a fake closing marker of the untrusted block, a fake recipe in JSON-LD); `answers.json`, what a model those pages fooled could answer, each with the reason it must be refused (or `null` for the two sane answers) | `renegade-recipes` (`from_model`), `renegade-ai` (`untrusted`) |
| `reforge/` | Reforge (D95): `article.html`, a made-up news article on `news.example` with what a rebuilt view must leave out (ad frames, scripts, handlers, styles, a sponsored box and a newsletter form inside the text, `javascript:` and `data:` addresses), and `article.json`, the spec's example extractor for it | `renegade-recipes`, the `reforge` tests |
| `vault/` | Password managers' CSV exports, made by hand in each one's columns with made-up sites, people and passwords: `chrome.csv` (Chrome and Edge; a quoted comma and quote, a password over two lines, a duplicate row), `firefox.csv` (every field quoted, Windows line ends), `bitwarden.csv` (a secure note among the logins, a login with two addresses), `1password.csv` | `renegade-vault`'s `transfer` tests and its import test, `renegade-app`'s `settings_import_export_and_check_the_vault` |
| `updater/` | `signed.exe`: an empty Rust program (`fn main() {}`), signed with SHA-256 by `Set-AuthenticodeSignature` with a throwaway self-signed certificate made for it, whose private key was deleted; `test-signer.cer`: that certificate; `other-signer.cer`: another throwaway one, which did not sign it | `renegade-updater`, the `authenticode` tests |
| `shield/<page>/` | `requests.json`: the page's address (`page`) and its requests in order, each with its `type` in the filter syntax (`script`, `xmlhttprequest`…), who asked (`source`, when not the page or its origin), the verdict layer 1 must give it (`expect`: `allow` or `block`) and, for a known gap, a `todo` saying why it does not yet; `rules.txt`: the filter rules the test compiles, in EasyList syntax | `renegade-shield`, the `fixtures` test |

The `fixtures` test checks every folder in `shield/`, with the `shield-core` pack's stand-ins for `$redirect` rules (`expect` is then `redirect`); the integrity allowlist has tests of its own. A request with a `todo` is listed, not failed; once a change makes it pass, the test fails until the `todo` is removed.

Fixtures written by hand use `.example` hosts.

## Adding a page

This is how a page where an ad got through, or that broke, becomes a test (the week of use that ends M2):

1. **In Renegade, on that page:** the flag next to the shield. Choose "An ad got through" or "The page is broken", say what you saw, **Save report**. The report goes to `<profile>/reports/<time>-<site>/`: `report.json` (the address, your note, the lists that were on, every request with what Shield did) and `page.html` (the page as it was). It stays on your computer.
2. **Make the fixture:** `cargo run -p renegade-shield --bin fixture -- <that folder> <name>` writes `shield/<name>/`. It compiles the lists that were on, as they are now in `<profile>/lists/`, copies the lines that decide each request into `rules.txt` under the name, title and licence of their list, checks that those lines alone decide every request the same way, and drops each query that no rule needs. Requests whose verdict changed since the report are named. `adblock` never names a `redirect-rule` line that chose a stand-in, so the tool looks for it among the lists' lines with a `redirect` option, halving them until the fewest that give the stand-in remain. Requests the copied lines still do not decide are named, and the missing line is copied from the list by hand.
3. **Point it at the problem:** find the request the report is about (for an ad, `page.html` shows the element and where it came from), set its `expect` to what Shield should do, and add a `todo`. For something layer 1 cannot fix (an element to hide, a script to disarm), say so in the `todo`; the later layers' fixtures take it from there.
4. **Before committing:** rewrite `about` to say what the page is, and read the diff for anything about you: names, addresses, account numbers in a path (AGENTS.md rule 1). Never commit `page.html` or anything copied from it but the few elements a test needs, rewritten on `.example` hosts ([D23](../../docs/DECISIONS.md)).

`rules.txt` lines stay under their lists' licences, which the file names.

## M2's acceptance run

[docs/specs/shield.md](../../docs/specs/shield.md)'s first M2 acceptance item: with the default lists, 30 recorded ad-heavy pages show no ad and fail no verifier probe. The pages are public, picked for the purpose (news, recipes, weather, forums, shops, downloads; twelve languages), and need no sign-in. They were recorded on 2026-11-24 by driving a debug build over DevTools (`--remote-debugging-port`) from Western Europe, on a fresh profile with the default lists: each page loaded, left ten seconds for the verifier's looks and Cookie Monster, scrolled through, looked at in screenshots and by a script that looks for ad frames, ad containers, ad labels and consent banners, then saved with the Report button's own call and turned into a fixture by the `fixture` tool. Each fixture's `about` says what was seen. The reports with their pages stay on the recording computer (D23).

The fixtures check layer 1 only: every request still gets the verdict it got on the page. What was seen on screen is in this table, and the failures are listed for fixing in [docs/ROADMAP.md](../../docs/ROADMAP.md) (M2, "Where the acceptance stands"). No fixture marks a request with a `todo`: as far as the reports show, the ads that showed came from the sites' own hosts and scripts (DER SPIEGEL's through an ad recovery script, CHIP's probably from its publisher's own image server), and no request was found whose verdict alone would take away what was seen. Those gaps are layer 2's and Cookie Monster's.

| Fixture | Page | Result |
|---|---|---|
| `news-cnn` | CNN International (en) | passed |
| `news-dailymail` | Daily Mail (en, UK) | passed |
| `news-spiegel` | DER SPIEGEL (de) | **failed**: an ad recovery script's billboard and skyscraper, on one of two visits |
| `news-ntv` | n-tv (de) | **failed**: an empty black billboard space |
| `news-20minutes` | 20 Minutes (fr) | **failed**: consent or pay; the tab sent to the subscription page |
| `news-repubblica` | la Repubblica (it) | **failed**: consent or pay wall |
| `news-marca` | MARCA (es) | **failed**: consent or pay banner, no rule for it |
| `news-nu` | NU.nl (nl) | **failed**: DPG Media's privacy gate hidden, an empty page left |
| `news-onet` | Onet (pl) | **failed**: a paid partnership banner, empty "REKLAMA" placeholders |
| `news-hurriyet` | Hürriyet (tr) | passed |
| `news-timesofindia` | The Times of India (en, India) | passed (the site's own promotions show) |
| `news-chosun` | The Chosun Ilbo (ko) | passed |
| `recipe-allrecipes` | Allrecipes (en, US) | passed |
| `recipe-chefkoch` | Chefkoch (de) | **failed**: consent or pay banner stayed |
| `recipe-marmiton` | Marmiton (fr) | **failed**: consent or pay dialog after the refusal |
| `recipe-giallozafferano` | GialloZafferano (it) | passed |
| `weather-weathercom` | The Weather Channel (en, US) | passed (its video player shows an error) |
| `weather-wetteronline` | WetterOnline (de) | passed |
| `weather-ilmeteo` | iLMeteo (it) | passed |
| `forum-reddit` | r/AskReddit (en) | passed |
| `forum-citydata` | City-Data forum (en, US) | passed |
| `forum-gutefrage` | gutefrage.net (de) | **failed**: consent or pay banner stayed |
| `wiki-fandom` | Harry Potter Wiki on Fandom (en) | **failed**: a native ad in the right rail |
| `shop-amazon` | Amazon.de, "laptop" | passed |
| `shop-ebay` | eBay.com, "laptop" | **failed**: eBay's sponsored banner, listings and carousel |
| `shop-idealo` | idealo (de) | **failed**: a banner labelled "Gesponsert" |
| `download-softonic` | Softonic (en) | passed |
| `download-uptodown` | Uptodown (en) | passed |
| `download-sourceforge` | 7-Zip on SourceForge (en) | **failed**: a paid "Featured" listing |
| `download-chip` | CHIP downloads (de) | **failed**: an "Anzeige" ad; text unreadable on black |

15 of 30 pass. No verifier probe failed on any page; the verifier hid an anti-adblock wall on a page left out of the 30 (Fox News) and let two pages scroll again. Of the 15 failures, 7 are consent-or-pay walls: refusing leaves the page asking for consent or money, which Cookie Monster's ladder does not cover (O21 in [docs/DECISIONS.md](../../docs/DECISIONS.md)).

### Consent platforms

The ten most common consent platforms, each refused live on a real site. The `consent-<platform>` fixtures keep those pages' requests: the platform's own scripts must stay allowed, since Cookie Monster refuses through them. A fixture cannot check the "rejected" state itself: that needs the platform's scripts run in the engine, and fixtures keep no scripts (D23). Until a replay archive outside the repository exists, the rejected state is checked live, as here, and on the hand-made Complianz banner of `tests/agent/`.

| Platform | Live, 2026-11-24 | Fixture |
|---|---|---|
| OneTrust | refused (Food.com), refused and checked (Allrecipes, Fandom) | `consent-onetrust` |
| Cookiebot | refused and checked (cookiebot.com) | `consent-cookiebot` |
| Didomi | refused and checked (didomi.io, Softonic); consent or pay after it on Marmiton and 20 Minutes | `consent-didomi` |
| Sourcepoint | refused (The Guardian, DER SPIEGEL, n-tv, WetterOnline, The Weather Channel, CHIP) | `consent-sourcepoint` |
| InMobi Choice (Quantcast) | refused (The Express), then the site's own consent-or-pay wall | `consent-inmobi` |
| TrustArc | refused and checked (IBM); **not recognized** on trustarc.com, whose newer dialog stayed | `consent-trustarc` |
| Usercentrics | refused and checked (usercentrics.com, idealo) | `consent-usercentrics` |
| Complianz | refused and checked (really-simple-ssl.com); complianz.io shows none under Global Privacy Control | `consent-complianz` |
| CookieYes | refused and checked (cookieyes.com) | `consent-cookieyes` |
| iubenda | refused and checked (GialloZafferano, la Repubblica); **not recognized** on iubenda.com, whose newer banner stayed (the last resort hides it with PR 47) | `consent-iubenda` |

Also refused on the way: consentmanager (SourceForge; Chefkoch and gutefrage then consent or pay), Google's Funding Choices (Hürriyet), Ketch (AccuWeather), Cookie-Script (Uptodown), and Reddit's and eBay's own banners.
