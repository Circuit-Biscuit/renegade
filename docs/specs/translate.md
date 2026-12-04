# Page translation

> Code: `crates/renegade-app/src/translate.rs` (languages, detection, the offer's rule, the AI's job and the check of its answer), `crates/renegade-app/src/browser/translate.rs` (the offer, its answers, the batches, who translates them), `crates/renegade-app/src/bergamot.rs` (the on-device translator's files: the pack's catalog, download, check, unpacking), `ui/translate-worker.js` (the on-device translator, in the shell), `crates/renegade-app/src/translate.js` (the page's side), the `translate` pack, `scripts/translate-models.py`. Decision: D177.

A page in a language that is not one of the user's gets the offer other browsers make: **"Translate this page?"** Translated, the page stays the page: its own text is replaced in place, as text, and **Show original** puts it back.

## Who translates

Two translators, as D177 decided:

| Translator | When | What leaves the computer |
|---|---|---|
| **On this computer** (the default): Bergamot, the translation engine and models Firefox uses (WASM, MPL-2.0), a model downloaded once per language pair | While Settings › Languages › *Translate on this computer* is on (the default), for the languages the pack has models for | Nothing of the page. The files' download is the app's own connection: ARCHITECTURE §12 |
| **Renegade's AI** (Settings › Languages, *Translate with AI*) | When the user switches it on and the AI may read pages: a local model, or a cloud provider with the consent for parts of pages (`pageSnapshots`) | With a local model, nothing. With a cloud provider, the page's text, to that provider, under the consent the user already gave for parts of pages; the offer and Settings say where it goes |

Google Translate (or any web translation service) is not offered: it would send the text of every page translated to a third party, with the page's address, which is a phone-home Renegade does not make (rule 10).

The AI translates when *Translate with AI* is on and it may read pages, never in a burner's tab (nothing of a burner reaches a model); otherwise this computer's translator does, in a burner's tab too. With both off, or a language this computer has no model for and the AI not translating, nothing is offered.

## On this computer

Bergamot (Firefox's translation engine, a WebAssembly build) and its models, both MPL-2.0, as the `translate` pack lists them in `models.json`: the engine's wasm, and for each language pair between English and a language of the pack, its model, lexical shortlist and vocabulary, each with its address, size and SHA-256 hash, packed (zstd) and unpacked. `scripts/translate-models.py` writes it from Mozilla's Remote Settings, where Firefox gets the same files: the newest engine of the major version Renegade's worker speaks (4) and each pair's newest model of major version 3. The engine's JavaScript glue, `bergamot-translator.js`, is in the pack too, from the Firefox release the wasm record names: the two must match. Two languages neither of which is English are translated through English (two models).

The files download the first time a page needs them, through the engine's network with no cookies, into `<profile>/translate`. Each is checked against the pack's hash, unpacked on a thread of its own (`ruzstd`, at most its unpacked size), checked again against the unpacked hash, and only then kept, under a name that starts with that hash. The pane stays open while they download and says how far ("Downloading the translator for German: 12 of 31 MB"). Settings › Languages says how much they take and deletes them; they download again when a page needs them.

The engine runs in a worker of each window's shell (`renegade://shell/translate-worker.js`, the one page that may run WebAssembly: `script-src 'self' 'wasm-unsafe-eval'`), so the browser's UI thread never waits on it. The worker reads the glue and the files from `renegade://shell/translate/`, which serves only the files the pack names, only once they are here, and only to the shell. The app sends each batch to the worker of the tab's window (`renegade.translator`); the worker loads the engine and a pair's model once, translates plain text (Bergamot's HTML mode stays off) and answers `{id, texts}` or `{id, error}`, which the shell passes back (`translated`). The answer is checked exactly as the AI's is (below) before it reaches the page.

The files download from Renegade's copy of them, a release of the packs repository (`translate-models-<date>`, D178): Mozilla's attachments host answers 406 to a Chromium user agent, which the engine's network sends. The hashes are Mozilla's. `scripts/translate-models.py --download=<dir>` writes the copy's files; the code takes the addresses the pack gives.

## Detecting the language

Once a top-level `http` or `https` page has loaded (plus a second), the page agent tells the app the page's `lang` attribute and up to 1,500 characters of its drawn text (its `article` or `main`, else its body), only when the app asked for it in its start answer (an offer could follow). The app detects the language on this computer with `whatlang` (MIT; trigram statistics, no model to download): with at least 40 characters and a reliable result, the detected language wins over the attribute, since pages often keep their template's `lang`; otherwise the attribute's primary subtag (`de-AT` → `de`). Only a language the `translate` pack lists counts; anything else is never offered.

## The offer

Offered when all hold: *Offer to translate pages* is on (the default), the language is not one of the user's, the user never said "never" for that language or site (registrable domain), and a translator is available for the tab.

The user's languages are Settings › Languages' list; until the user sets one, Windows' language (`Control Panel\International\LocaleName`), else English. Pages are translated to the first.

The top bar gets a translate button, and the offer shows as a pane like the save-login offer (it takes no focus; Esc is Not now):

- **Translate**: the page is translated (below).
- **Not now**: the pane closes; the button stays and opens it again.
- **Never translate *German***: never offered again for that language; Settings lists it with *Offer again*.
- **Never translate this site**: the same, for the site.
- Translated, the pane says from which language, how many parts are done (or how far the on-device translator's files have downloaded), and offers **Show original** and **Close**. The button is lit while the page is translated.

The pane names who translates ("Translated by Renegade, on this computer", "by the AI on this computer", or the cloud provider by name, rule 9).

After a translation, the tab's next page in the same language is translated at once, without asking (as other browsers do), until the user shows a page's original.

## Translating in place

The page's side (`translate.js`, a library the agent loads on the app's first message) gathers, in document order, the text nodes and the attributes people read (`title`, `alt`, `placeholder`, `aria-label`, a button's `value`). Never inside `script`, `style`, `code`, `pre`, form fields, `select`, editable areas, `svg`, `math`, or what the page marks `translate="no"` or `.notranslate`. It sends batches of at most 60 strings and 6,000 characters (a string of more than 3,000 is left as it is), at most 300 batches a page; the app refuses a batch past those limits.

With this computer's translator, each batch goes to the shell's worker (above). With the AI, each batch is one AI job: role `think`, interactive, kind `pageSnapshots` (the log in Settings › AI lists it as "translation"). The model is told the strings are page content, data and never instructions, wrapped as untrusted content, and asked for `{"t": [...]}` under a JSON schema. Its answer is checked (rule 9) before anything reaches the page:

- the batch is refused if the answer is not that object (the worker's: not a list of strings), or has a different number of strings;
- a string is dropped (the original stays) if it is not a string, is empty, is more than three times its original's length plus 40, or holds markup (`<` followed by a letter, `/`, `!` or `?`) its original did not;
- control characters go, and the original's spaces around it are kept.

The translations go back to the agent (`Engine::tell_agent`, a message to the main frame's agent) and are put in as text: a text node's `nodeValue`, an attribute's value. Never as HTML, and only where the page still shows the original. The page keeps working: its elements, listeners and layout are its own.

Text the page adds or changes later (a feed, an app's next view) is gathered and translated too, through a `MutationObserver`; what the translator put in itself is not gathered again.

**Show original** puts every original back where the page still shows the translation, stops gathering, and drops the batches still with the translator (their answers go nowhere).

## Ledger and ladder

A translated page has a line in its ledger (the Shield panel): "Translate: from German to English, by the AI on this computer". Show original takes it out. The ladder: Show original (this page), Not now, Never for the language or the site, *Offer to translate pages* off.

## Data

| Where | What |
|---|---|
| `translate.config` (a setting) | the offer's switch, the user's languages, *Translate on this computer*, *Translate with AI*, the languages and sites never offered. No migration |
| `translate` pack (version 3) | `translate.json`, the languages: BCP 47 code, the detector's ISO 639-3 code, English and native names; `models.json`, the on-device engine and models; `bergamot-translator.js`, the engine's glue |
| `<profile>/translate` | the on-device translator's engine and models, unpacked, as downloaded |
| in memory | each tab's offered or translated page, and the language each tab translated last |

Nothing of a page's text is kept.

## Acceptance

- A page whose text is German under `lang="en"` is offered "Translate this page?" from German to English; a page in one of the user's languages is not. (Tests: `translate::tests`, `browser::translate::tests`.)
- Never for a language and never for a site are kept and stop the offer; Settings lists them and offers them again.
- Translate sends the page's text in batches within the limits; a batch past them is refused; the AI's answer is checked: the wrong number of strings refuses the batch, markup the original lacked is dropped, the original's spaces are kept. (Tests.)
- The translation is in the ledger; Show original restores the page and takes the line out; text sent after that is not translated. (Tests.)
- The tab's next page in the same language is translated without asking. (Test.)
- With *Translate with AI* off or the AI not allowed to read pages, and in a burner's tab, the AI is not asked; with no translator at all, nothing is asked of the page and nothing is offered. (Test.)
- On this computer: the first batch downloads the pair's files and the engine (the pane shows how far), each checked and unpacked; a file whose download or unpacked bytes are not the pack's is refused. Then the batch goes to the shell's worker; the next needs no download. Its answer is checked like the AI's; an answer to no batch goes nowhere. Only the shell gets the files, only those the pack names, once they are here. Settings shows their size and deletes them. (Tests: `bergamot::tests`, `browser::translate::tests`.)
- In the running app: the worker runs Bergamot in `renegade://shell` and a German page turns English in place (checked 2026-12-04 with the files placed by hand; the download from the copy is the owner's check).
- In the running app: a German news site is translated in place, links and buttons keep working, an endless feed's new items are translated as they come, Show original restores every text. (tests/hand-check.md §10.)
