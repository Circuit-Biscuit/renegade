# identity pack (seed copy)

What personas tell the web about who they are (docs/specs/personas.md, Part 4; ARCHITECTURE §11). Data, so users can edit it and nothing in the code depends on any entry. Built into the app until the packs channel delivers packs.

| File | What | From |
|---|---|---|
| `characters.json` | The name pool (`names`: a character and the work it is `from`) and the place pool (`places`: a fictional place, the work it is `from`, its real-world `standIn` with the `latitude` and `longitude` the geolocation API answers, and the IANA `timeZone` strict mode reports). A new persona draws one of each, from its own seed, and keeps them: editing the pools changes only personas made after | Written for Renegade: well-known characters and places of books, films and games; stand-ins are filming locations or the places the stories are set in |
| `devices.json` | The plausible device answers sites get (Part 4, "What sites are told"): `cores`, the CPU core counts a site may be told (`navigator.hardwareConcurrency`). Each persona tells each site one of the two smallest that are not below the machine's own (so no page gets fewer threads than it could use), the same one every time. `gpus`, the graphics cards a site may be told of: WebGL's unmasked `vendor` and `renderer`, and WebGPU's `webgpuVendor` and `architecture` for the same card. Each persona tells each site one, the same every time. Windows ones only, until Renegade runs elsewhere | Written for Renegade: core counts common on desktop machines; common desktop graphics cards as Chrome on Windows names them |
| `accounts.json` | Where a site's pages say who is signed in (`accounts`: a `site`, a registrable domain, and a `pattern`, a regular expression with one group, matched against the page's HTML as it is once the page has loaded), so the account chip can show the account each persona is signed in as. Read on this computer, kept on this computer | Written for Renegade from the sites' own pages: GitHub's `user-login` meta tag |
| `truth.json` | The sites where truth mode is offered on a visit (`offer`: registrable domains): speed tests, benchmarks and graphics reports, which need the real machine. The identity card asks; nothing is switched on without the user | Written for Renegade: well-known speed tests, benchmarks and WebGL and WebGPU report pages |
| `signin.json` | Sign-in providers (`providers`: registrable domains) that bounce tracking never clears: a silent single sign-on passes through one when the user is already signed in there (docs/specs/personas.md, "Bounce tracking"; D49) | Written for Renegade: the identity providers most sites sign in with |

More of the device answers and truth-mode presets join this pack with identity protection (M3).

## Licence

Written for Renegade: AGPL-3.0-or-later, like the rest of it. Names of works, products and sites in it are their owners', used only to name them.
