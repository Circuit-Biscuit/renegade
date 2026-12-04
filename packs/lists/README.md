# lists pack (seed copy)

The filter lists and host lists Shield can use (docs/specs/shield.md, layer 1; ARCHITECTURE §12, "Filter list origins"). The seed copy built into the app; the pack itself, and its new versions, belong in the packs repository: change both.

| File | What | From |
|---|---|---|
| `lists.json` | Each list's id, name, publisher's address and mirrors, format, whether it is on by default, and whether its scriptlet rules are trusted | Written for Renegade |

## Licence

`lists.json` is Renegade's (AGPL-3.0-or-later). It holds addresses, not the lists: Renegade downloads each list from its publisher on the user's computer and does not redistribute it. The lists' own terms (THIRD-PARTY-NOTICES.md):

| List | Licence or terms |
|---|---|
| EasyList, EasyPrivacy | GPL-3.0 or CC BY-SA 3.0 (https://easylist.to/pages/licence.html) |
| uBlock filters (main, Privacy, Badware risks, Quick fixes, Unbreak) | GPL-3.0 (https://github.com/uBlockOrigin/uAssets) |
| Peter Lowe's list | No licence stated; the author invites combining it with other lists (https://pgl.yoyo.org/adservers/) |
| AdGuard Base, AdGuard Tracking Protection | GPL-3.0 (https://github.com/AdguardTeam/AdguardFilters) |
| StevenBlack unified hosts | MIT for the project; some lists it merges carry their own terms (https://github.com/StevenBlack/hosts) |
| OISD big | GPL-3.0 (https://oisd.nl/faq) |
| HaGeZi Multi PRO | GPL-3.0 (https://github.com/hagezi/dns-blocklists) |

A list added here needs its licence in this table and in THIRD-PARTY-NOTICES.md.
