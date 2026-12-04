# sites pack (seed copy)

Built-in recipes for particular sites (docs/specs/recipes.md, origin `pack`; ARCHITECTURE §11): what Renegade's mechanisms need to know to aim at one site, kept out of Rust (AGENTS.md, rule 4) so that it can change the same day the site does. The seed copy built into the app. The pack itself, and its new versions, are in the packs repository (`Circuit-Biscuit/renegade-packs`, docs/specs/updater.md, Packs): change both. A recipe that changes needs its next version (`version`, and the number at the end of `id`). Each file is one recipe, validated like any; Settings › Shield › Site fixes lists it as built in, where it can be switched off.

| File | What | From |
|---|---|---|
| `youtube.json` | YouTube (docs/specs/shield.md, YouTube): its ad and measurement endpoints (layer 1); cosmetic rules for promoted items, the ad-blocker dialog and the "Experiencing interruptions?" toast; the JSON paths taken out of the player, next, browse, search and shorts answers and out of the watch, home and results pages' inline data (`adPlacements`, `playerAds`, `adSlots`, `adSlotRenderer` wherever a feed nests it); `set-constant` and `json-prune` scriptlets as a second line; the player guard's selectors (the player, its ad state, the skip buttons, the dialog) | Written for Renegade, from the names uBlock Origin's own YouTube rules use and the page's structure |

## Licence

Written for Renegade: AGPL-3.0-or-later, like the rest of it. Names of works, products and sites in it are their owners', used only to name them.
