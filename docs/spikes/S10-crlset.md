# S10: Certificate revocation data without the component updater

> M12 spike, for D37 and O18. No spike code of its own: the app itself, a profile prepared by hand, and DevTools (`--remote-debugging-port`) to navigate and read the result. Chromium's source read at `main` on googlesource.com (November 2026).
> Checked on Windows 11 x64 with `cef` `156.7.0+156.0.31` (CEF 156.0.31, Chromium 156), November 2026.

## Result

**Works on stock CEF.** Chromium's CRLSet component, once registered, loads whatever CRLSet is already on disk in the user data folder, and a certificate it lists then fails with `net::ERR_CERT_REVOKED`. What stopped it in Renegade was `--disable-component-update` (D20): that switch skips the registration of every component, so nothing on disk is read either. Without the switch, and with the component updater still pointed at a closed port on this machine (`--component-updater=url-source=http://127.0.0.1:9/`), the components register, load what is on disk, and their update checks never leave the computer. No CEF API and no command-line switch takes a CRLSet; the file on disk is the only way in.

## How Chromium loads a CRLSet

From Chromium's source:

- `chrome/browser/chrome_browser_main.cc`: `component_updater::RegisterComponentsForUpdate()` runs only without `--disable-component-update`. CEF's Chrome runtime runs this code.
- `chrome/browser/component_updater/crl_set_component_installer.cc`: the CRLSet component's folder is `CertificateRevocation` under the user data folder (CEF's `root_cache_path`, Renegade's `<profile>/engine`). When the component is ready, `ComponentReady` reads the file `crl-set` from the version's folder and hands its bytes to the cert verifier service (`CertVerifierServiceFactory::UpdateCRLSet`).
- `components/component_updater/component_installer.cc`: at registration, the installer looks through the component's folder for subfolders named as versions (`CertificateRevocation/<version>/`), takes the highest one whose `manifest.json` reads and whose installer policy accepts it (for CRLSets: the file `crl-set` exists), calls `ComponentReady` for it, and **deletes the other version folders**. No signature is checked at this point: the CRX signature is checked only when the updater downloads a version.
- `services/cert_verifier/cert_verifier_service_factory.cc`: a CRLSet replaces the one in use only if its `Sequence` is higher.
- `net/cert/crl_set.cc`: the format. A little-endian `u16` header length, a JSON header (`Version` 0, `ContentType` "CRLSet", `Sequence`, optional `NotAfter`, `BlockedSPKIs`…), then per issuer: the SHA-256 of its SPKI, a count, and revoked serial numbers.
- `net/cert/internal/revocation_checker.cc`: a key in `BlockedSPKIs`, or a serial listed under its issuer, is revoked **whether the CRLSet has expired or not**. Expiry only stops the CRLSet from vouching that a leaf is *not* revoked.

## What was tried

A crafted CRLSet (sequence 99999, `BlockedSPKIs`: the SHA-256 of the SPKIs of every certificate in example.org's two chains, ECDSA and RSA), with a `manifest.json` of version `99999`, put in a fresh profile at `<profile>/engine/CertificateRevocation/99999/`. Then `renegade.exe --profile=… --remote-debugging-port=… "--vmodule=*component*=2,*crl*=2" https://example.org/`, and after 15 seconds a DevTools `Page.navigate` to `https://example.org/?third`.

| Run | Result |
|---|---|
| With `--disable-component-update` (as D20 had it) | Page loads. No component registers: the engine log has no CRLSet line, the folder is untouched |
| Without it, `url-source` still local | Engine log: `StartRegistration for CRLSet`, then `Component ready, version 99999 in …\CertificateRevocation\99999`, about 0.1 s after start. The navigation fails with `net::ERR_CERT_REVOKED`: Chromium's "Your connection is not private" page, with no way to proceed |
| Same, but only the leaf keys `openssl s_client` was given | Page loads: the CDN gave Chromium another certificate. Blocking the whole chain (above) is what tells the mechanism apart from a wrong guess about which certificate is served |
| `https://expired.badssl.com/` | `net::ERR_CERT_DATE_INVALID`: certificate errors reach the page as in Chrome, Renegade's request handlers do not hide them |
| The build (D150) | A fresh profile: the app writes the seed copy to `CertificateRevocation/10943/`, and the engine log says `Component ready, version 10943` |
| Google's CRLSet | Fetched as a maintainer would (`scripts/crlset.py`): the component's CRX from Chromium's component update service, 38 KB; inside, `crl-set` (33 KB: sequence 10943, 208 issuers, 177 blocked keys, `NotAfter` four days after the fetch), `manifest.json` and a BSD-style `LICENSE` |

## Traps

- **The first page of a start can beat it.** The CRLSet is applied a moment after registration, on a background task; the first navigation of a start (a URL on the command line) loaded before it. The next navigation of the same page was refused: when a CRLSet arrives, earlier verifications are not reused. ⚠ Tabs restored at start are assumed to behave the same.
- **Every component registers.** Without `--disable-component-update`, the Widevine, Safe Browsing, PKI metadata, optimization guide and twenty other components register too: each gets an empty folder in `<profile>/engine`, and their update checks (the first a minute after start, then every five hours) go to the closed local port. The idle capture (`tests/platform/idle-capture.ps1`) is what shows nothing leaves; see below.
- **The highest version wins, and the rest are deleted.** A profile that once had Google's own CRLSet (before D20) keeps it only while its version is higher than the pack's; Chromium deletes the lower folder each start, and the app writes it again at the next. Sequence numbers only grow, so a fresh pack wins.
- **Which certificate a site serves depends on the client.** Testing with a site's key needs the whole chain blocked, or the key read from the browser itself.

## Idle capture

`powershell -ExecutionPolicy Bypass -File tests\platform\idle-capture.ps1 -Minutes 3` on the build without `--disable-component-update`, a fresh profile and a restart: nothing new. The first start shows the filter lists (as always), WPAD and Chromium's IPv6 route check; both runs show the component updater's checks, each to `http://127.0.0.1:9/` on this machine; Windows saw no connection on the restart. The same list `tests/platform/README.md` expects.

## What this means for the build

- Drop `--disable-component-update` from `quiet.rs`; keep `--component-updater=url-source=http://127.0.0.1:9/`, which already caught the components that registered anyway (D20).
- A `crlset` pack carries the CRLSet (base64, since packs are text). At each start, before the engine starts, the app writes it to `<profile>/engine/CertificateRevocation/<sequence>/crl-set` with a `manifest.json` naming that version. No engine patch, no new connection: the data comes through the packs channel (ARCHITECTURE §12 already lists it).
- The CRLSet itself comes from Google's component update service, fetched by a maintainer script for the packs repository and the seed copy. The app never asks Google for it.
