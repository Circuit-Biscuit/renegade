# translate pack (seed copy)

The page translator's data (docs/specs/translate.md, D177). The seed copy built into the app; the pack itself, and its new versions, belong in the packs repository: change both.

| File | What | From |
|---|---|---|
| `translate.json` | `languages`: each language Renegade names and offers to translate: its BCP 47 primary subtag (`code`), the ISO 639-3 code the language detector reports (`iso3`, or `null`), its English `name` and its `native` name | Written for Renegade from the detector's (whatlang 0.18) list of languages; names from the languages' usual English and native names |
| `models.json` | The on-device translator: `engine` (Bergamot's version, release, the Firefox release whose glue matches, and its wasm) and `pairs` (for each pair between English and a language of `translate.json`, the model's version and its files: `model`, `lex`, `vocab` or `srcvocab` and `trgvocab`). Each file: name, address, size and SHA-256 (`sha256:…`) zstd-packed, and unpacked | `python scripts/translate-models.py`, from Mozilla's Remote Settings (`translations-wasm-v2`, `translations-models-v2`); the addresses are Renegade's copy, a `translate-models-<date>` release of the packs repository, with `LICENSE` and `NOTICE.md` (D178); MPL-2.0 |
| `bergamot-translator.js` | Mozilla's JavaScript glue for that wasm (`loadBergamot`), unchanged | The same script, from the Firefox release `models.json` names (`toolkit/components/translations/bergamot-translator/`); MPL-2.0 |

A page whose language is not listed is never offered. Renegade refuses a `models.json` with an address that is not `https`, a file name that is not a plain name, a hash that is not SHA-256, a file over 200 MB, a pair without a model and vocabulary or listed twice, and a glue without `loadBergamot`. Renegade refuses a pack with a code that is not two or three lowercase letters, a repeated code or `iso3`, an empty name or an unknown field, and rolls back to the version before.
