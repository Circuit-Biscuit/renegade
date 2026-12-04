# models pack (seed copy)

The local AI's data (docs/specs/ai.md, D8, D76). The seed copy built into the app; the pack itself, and its new versions, belong in the packs repository: change both.

| File | What | From |
|---|---|---|
| `models.json` | `probes`: the local AI runtimes Renegade looks for (ports, API path, commands on `PATH`). `models`: the models it knows, by Ollama library name, with the roles they suit and their download size. `tiers`: the pick per hardware tier, by role | Written for Renegade. Model entries seeded from what was known in mid-2026; each entry's `checked` is the day it was checked against the Ollama library (`null`: not yet) |

## Licence

Written for Renegade: AGPL-3.0-or-later, like the rest of it. Names of works, products and sites in it are their owners', used only to name them.
