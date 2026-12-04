# Nudges

> Crate: `renegade-app`, data in the `nudges` pack. Milestone: M10. Small feature; keep it small.

## Make the internet free again

Renegade supports the **Make internet free again** movement started by ArtCraft. When the user goes to the site of certain paid creative and office products, Renegade tells them a free alternative exists and offers to take them there.

### Behaviour

- Trigger: a **top-level navigation** to a host in the `nudges` pack. Not sub-resources, not frames, not background tabs until they are viewed.
- The page loads underneath. A large card sits over it:

  > **There's a free way to do this.**
  > *Product* costs money every month. *Alternative* is free, open source, and yours to keep.
  >
  > `[ Take me to ArtCraft ]`   `[ Continue to adobe.com ]`
  >
  > ☐ Don't ask again for *Product*

- **Take me there** opens the alternative in the same tab (the original stays one Back away).
- **Continue** dismisses the card. The user is never blocked from the site.
- Frequency: once per product per run of Renegade, so a paying customer is not nagged on every page. "Don't ask again" silences that product for good. Settings › Nudges has a master switch and the per-product list.
- The card is encouraging, not deceptive: it makes no claims about the paid product beyond "it costs money", and the decline button is as easy to hit as the accept button.

### The pack

```jsonc
{
  "nudges": [
    {
      "id": "photoshop",
      "product": "Adobe Photoshop",
      "hosts": ["adobe.com"],
      "paths": ["/products/photoshop*"],          // optional; omit to match the whole host
      "alternative": { "name": "…", "url": "…" },
      "message": null                              // optional override of the body text
    }
  ]
}
```

- Entries cover, at the owner's request: Adobe's products, AutoCAD, Substance, Microsoft Office. Every alternative is one of ArtCraft's own apps, listed at <https://getartcraft.com/apps> (the owner, 2026-11-24). That page names no product an app replaces, so the match below is Renegade's, by what each app does:

  | Product | ArtCraft app | Page |
  |---|---|---|
  | Adobe Photoshop | PhotoCraft (image editor) | `https://getartcraft.com/apps/photocraft` |
  | Adobe Illustrator | VectorCraft (vector illustration) | `https://getartcraft.com/apps/vectorcraft` |
  | Adobe Premiere Pro | FilmCraft (video editor) | `https://getartcraft.com/apps/filmcraft` |
  | Adobe Lightroom | LightCraft (photo library and raw developer) | `https://getartcraft.com/apps/lightcraft` |
  | Adobe Acrobat | PdfCraft (PDF workbench) | `https://getartcraft.com/apps/pdfcraft` |
  | Adobe After Effects | EffectCraft (motion graphics and VFX) | `https://getartcraft.com/apps/effectcraft` |
  | Adobe Animate | AniCraft (2D vector animation) | `https://getartcraft.com/apps/anicraft` |
  | Adobe InDesign | DesignCraft (page layout and publishing) | `https://getartcraft.com/apps/designcraft` |
  | Adobe XD | FigCraft (interface design) | `https://getartcraft.com/apps/figcraft` |
  | Adobe Audition | SoundCraft (digital audio workstation) | `https://getartcraft.com/apps/soundcraft` |
  | Adobe Substance 3D Painter | TextureCraft (3D texture painting) | `https://getartcraft.com/apps/texturecraft` |
  | Adobe Substance 3D Designer | MaterialCraft (procedural materials) | `https://getartcraft.com/apps/materialcraft` |
  | AutoCAD | CADCraft (computer-aided design and drafting) | `https://getartcraft.com/apps/cadcraft` |
  | Microsoft Word | WordCraft (word processing) | `https://getartcraft.com/apps/wordcraft` |
  | Microsoft PowerPoint | DeckCraft (presentations) | `https://getartcraft.com/apps/deckcraft` |
  | Microsoft Excel | GridCraft (spreadsheets) | `https://getartcraft.com/apps/gridcraft` |

  The table goes into the `nudges` pack in M10, with each product's own hosts and paths. On 2026-11-24 most of these apps were marked "in development" or "early alpha": M10 checks each app's page before its entry ships, and leaves out an entry whose app is not out yet.
- A more specific entry (with `paths`) wins over a host-wide one, so the card can name the exact product when the URL makes it clear.

### Acceptance

- Navigating to a fixture host in the pack shows the card over the loaded page; "Continue" removes it and the page is fully usable.
- The card appears once per session per product, and never after "Don't ask again".
- A sub-resource or frame request to a listed host does not trigger it.
- With the master switch off, nothing appears.

## As built (M10, D152)

- **The pack:** `packs/nudges/nudges.json`, a seed copy built in and updated through the packs channel like the others (D39), loaded at start. 16 entries, one per row of the table above; every app's page listed installers on 2026-11-28, so none was left out. Entries name product pages only (`paths`), no host-wide entry, so Adobe's, Autodesk's and Microsoft's other pages never ask. `paths` take `*` for any run of characters (`/*/microsoft-365/word*` covers every locale). The entry with the longest matching path wins (Lightroom's `/products/photoshop-lightroom*` over Photoshop's `/products/photoshop*`); a subdomain counts with its host.
- **Checked as input** (`nudges::from_pack`): unknown fields, a repeated or odd id, empty or long names, a host with a scheme, `www.` or no dot, a path not under `/` or the bare root, an alternative that is not `https`, or a message over 300 characters fail the pack, which is then rolled back.
- **The card** is a pane of the shell's popup window (D146), centred near the top of the page instead of under a button. It is not dimmed: the popup window is opaque and only as big as the card. The page stays usable around it, and a click on it is Continue. Esc is Continue too. Take me there navigates the same tab, so the product's page is one Back away. "Don't ask again" counts with either answer.
- **When:** a tab's address changes while it shows, or a tab shows (a background tab waits until it is viewed). Only the main frame's address is looked at, so sub-resources and frames never ask. Asking counts for the run, whatever the answer.
- **Settings › Nudges:** the master switch (`nudges.on`, on by default) and a box per product (unticked: in `nudges.silenced`, the same list "Don't ask again" adds to).
- **Network:** none. The card is bundled data; the pack comes over the packs channel (ARCHITECTURE §12), whose updates have their own switch.
- **Dropped:** the house ad, its first-run question and Settings slot. The owner chose nudges only on 2026-11-28 (O10, D152).

### Where the acceptance stands

- Card over the loaded page, Continue leaves it usable: in tests (`browser::nudge`): the card in the panel, the tab navigated only on Take me there. Not yet seen in the running app (hand check).
- Once per run per product, never after "Don't ask again": in tests (`nudges`, `browser::nudge`).
- Sub-resources and frames never ask: by construction, only a tab's main-frame `AddressChanged` asks.
- Master switch off, nothing appears: in tests.
