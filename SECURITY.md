# Security

## Reporting a problem

Please report vulnerabilities privately through this repository's **Security › Report a vulnerability** page (GitHub private vulnerability reporting). Do not open a public issue for something that could put users at risk.

Useful in a report: what you did, what happened, what you expected, and the version.

## This repository is public

Nothing secret may be committed. That includes:

- private keys and certificates that contain them (`.pfx`, `.p12`, `.key`, `.pem` private keys);
- API keys, tokens, passwords, `.env` files;
- personal data: names, e-mail addresses, machine names, absolute local paths.

`.gitignore` blocks the common file types, but it is a net, not a guarantee. Read your diff.

If a secret is committed: treat it as compromised, tell the owner, rotate it. Removing it from history afterwards does not make it safe again.

## Keys

| Key | Purpose | Private half lives | Public half lives |
|---|---|---|---|
| **Update signing key** (Ed25519) | Signs update manifests. This is what makes an update trustworthy | The Actions secret `UPDATE_SIGNING_KEY`, used only by the Release workflow; on a developer machine, outside the working tree (default `~/.renegade/signing/`) | `packaging/signing/update-signing.pub.pem`, compiled into the app |
| **Pack signing key** (Ed25519) | Signs data packs | The packs repository's Actions secret `PACK_SIGNING_KEY`, used only by its Sign packs workflow; on the machine that made it, outside the working tree (`~/.renegade/signing/`) | `packaging/signing/pack-signing.pub.pem`, compiled into the app |
| **Code-signing certificate** (self-signed for now) | Authenticode signature on Windows binaries | The signing user's certificate store; exported with its private key to the Actions secrets `AUTHENTICODE_PFX` (base64) and `AUTHENTICODE_PASSWORD`, used only by the Release workflow | `packaging/signing/renegade-selfsigned.cer` |

`scripts/new-signing-keys.ps1` creates the update key, the pack key and the certificate. It never writes a private key inside the repository, and re-running it keeps existing keys.

Rules:

- A private key is never copied into the working tree, pasted into an issue or a chat, or printed in CI logs.
- The self-signed certificate is not added to anyone's trusted roots by any script. A user who wants to trust it can import the `.cer` themselves.
- **Rotation:** the app carries the current update key and a next key. To rotate, publish an update signed with the current key whose build contains the new pair. If a key is lost or leaked, rotate immediately and say so in the changelog. The pack key rotates through a release: the app takes a list of pack keys, so a release carries the new public half beside the old one, then the packs are signed with the new key.

## What the app protects, and from whom

| Asset | Threat | Defence |
|---|---|---|
| The update channel | A tampered download or a compromised host | Signed manifests, every file hash-checked, atomic install, automatic rollback |
| The user's logins | Malicious pages, look-alike domains, hidden form fields | Encrypted vault keyed by the OS keystore; strict fill rules ([site-data-and-vault.md](docs/specs/site-data-and-vault.md)) |
| Browser internals | Web pages trying to reach `renegade://` or the bridge | Scheme and initiator checks on every call ([ARCHITECTURE §9](docs/ARCHITECTURE.md#9-shell-ui-and-the-bridge)) |
| Sessions in other personas | A page in one persona reading another's cookies | Separate storage directories per persona |
| The AI pipeline | A page that tries to instruct the model | Model output is only ever parsed as a declarative recipe scoped to that site ([recipes.md](docs/specs/recipes.md)) |
| The user's privacy from us | Our own code | No telemetry; every outbound connection is listed in [ARCHITECTURE §12](docs/ARCHITECTURE.md#12-what-renegade-itself-sends-over-the-network) |

## Out of scope

An attacker who already controls the user's OS account can read anything the user can. Renegade does not claim to defend against that.

Renegade cannot hide a public IP address by itself; see [personas.md](docs/specs/personas.md).
