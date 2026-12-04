# nudges pack (seed copy)

The free-alternative nudges (docs/specs/nudges.md, D152). The seed copy built into the app; the pack itself, and its new versions, belong in the packs repository: change both.

| File | What | From |
|---|---|---|
| `nudges.json` | `nudges`: each paid product (`id`, `product`), the `hosts` and optional `paths` of its pages, the free `alternative` (`name`, an `https` `url`) and an optional `message` for the card's body | Written for Renegade, from the owner's list (Adobe's products, AutoCAD, Substance, Microsoft Office) and the ArtCraft apps at getartcraft.com/apps. Each app page was checked on 2026-11-28 to list installers before its entry went in |

An entry whose app is not out yet stays out. Renegade refuses a pack with an entry it cannot trust (a host with a scheme, `www.` or no dot, a path that is not under `/`, an alternative that is not `https`, a repeated id, an unknown field), and rolls back to the version before.

## Licence

Written for Renegade: AGPL-3.0-or-later, like the rest of it. Names of works, products and sites in it are their owners', used only to name them.
