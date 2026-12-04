# crlset pack (seed copy)

Certificate revocation data for the engine (D150, [S10](../../docs/spikes/S10-crlset.md)). The seed copy built into the app; the pack itself, and its new versions, belong in the packs repository: change both.

| File | What | From |
|---|---|---|
| `crl-set.b64` | Chromium's CRLSet, base64: certificates and keys revoked, which Chromium refuses with `ERR_CERT_REVOKED`. At each start the app writes it to `<profile>/engine/CertificateRevocation/<sequence>/`, where Chromium's CRLSet component loads it | Google's published CRLSet (the CRLSet component of Chromium's component updater), fetched by `python scripts/crlset.py [folder]`: a maintainer step, never the app's |
| `LICENSE` | The component's licence (BSD-style), written by the same script | The CRLSet component |

Google publishes new CRLSets often; the one fetched on 2026-11-28 (sequence 10943) said it expires four days later. An expired CRLSet still revokes everything it lists; it only stops vouching that a certificate is not revoked. Refresh the seed copy before a release; the packs repository refreshes the pack itself.
