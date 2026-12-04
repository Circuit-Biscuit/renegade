# Site data and the vault

> Crates: `renegade-app` + `renegade-engine` (site data), `renegade-vault` (passwords and saved info). Milestones: M4 (site data), M5 (vault).
> Engine behaviour was checked in M0 by spike [S8](../spikes/S8-site-data.md).

---

## Part 1: site data

### Promise

Clearing a site's cache and storage is **one click on the toolbar**, not a trip through developer tools.

### Scrub

A **Scrub** button sits in the address bar.

- **Click:** runs the default preset on the current site in the current persona, then reloads. Done.
- **Arrow next to it:** opens the options.

```
 Scrub example.com                              as ● Work
 ───────────────────────────────────────────────────────
 ☑ Cache                         42 MB
 ☑ Storage (local, session, IndexedDB, cache storage)   8 MB
 ☑ Service workers               1
 ☐ Cookies                       signs you out
 ☐ Permissions                   camera, notifications
 ☐ Site fixes                    3 recipes
 ☐ Saved logins                  2 in the vault
 ☐ History for this site
 ───────────────────────────────────────────────────────
 Scope   ◉ This site   ○ This exact origin   ○ + third parties this page used
 Where   ◉ This persona   ○ All personas
 ───────────────────────────────────────────────────────
 Presets   [Dev refresh]  [Sign out]  [Forget site]  [＋ Save as preset]
                                        [ Scrub and reload ]
```

Built-in presets:

| Preset | Clears | Keeps |
|---|---|---|
| **Dev refresh** (default) | Cache, storage, service workers | Cookies, so you stay signed in |
| **Sign out** | Cookies | Everything else |
| **Forget site** | Everything, including history and site fixes | Nothing |

- The default preset for the single click is a setting, and can be set per site.
- Users can save their own presets and bind keyboard shortcuts to them.
- "Site" means the registrable domain and its subdomains; "exact origin" means scheme, host and port.
- Sizes are shown before clearing, so the user sees what they are about to drop.

> As built (M4, part one; `crates/renegade-app/src/scrub.rs`): the **Scrub** button and its arrow sit next to the address bar, on web pages. The button runs **Dev refresh** on the showing page's site, in the tab's own persona, and loads the page again past the cache once every command is done. The arrow opens the options as a pane in the sidebar, like the Shield panel (a dropdown over the page waits for the address bar's list window, M4): the site, its storage's size (`Storage.getUsageAndQuota`, added up over its origins), boxes for storage, service workers, cookies, site fixes, history for this site and the persona's whole cache, "This site" or "This exact origin", the three presets, and Scrub and reload. "This site" means every origin of the site Renegade has seen: the page, its requests, and the history's pages of the site. Site fixes are the site's recipes but the packs' (Renegade's own, which come back with the pack). Not yet (part two): the default preset per site, saved presets and their shortcuts, the rules below, "+ third parties this page used", "All personas", permissions (Renegade's own table comes with M3's prompts) and saved logins (M5).

### Rules that run by themselves

Per site, in the same panel:

- **Scrub when the last tab for this site closes**, with a chosen preset.
- **Never cache this site** (developer mode for one site): every load bypasses the cache until switched off.
- **Keep nothing** for a site: cookies and storage are session-only.

> As built (M4, part two): the Scrub panel has **This persona / All personas**, a name and **Save as preset** (the boxes ticked, under that name; a saved preset is a button with a × that deletes it; the built-in names are taken), and **Rules for this site**: the preset the Scrub button runs there, the preset run when its last tab closes, **Never cache this site** and **Keep nothing**. All of it is one setting, `scrub.rules` (JSON: `scrub::Rules`). "All personas" clears the site's origins in each other persona through one of its tabs (Storage commands go to the tab's context, whatever its page); a persona with no tab open is skipped and named, as in the storage manager. A rule for closing runs when the last tab of the site in a persona closes (not when the window closes): its history and site fixes at once, the rest through another tab of the persona, or the next one that opens in it (kept in memory only). **Keep nothing** clears storage, service workers and cookies then (with the chosen preset, if there is one): the data lasts while the site has a tab open, not until Renegade exits, and a site still open when Renegade exits keeps it. **Never cache** sends `Network.setCacheDisabled` to each of the site's tabs when their address changes to it (and enables the cache again when they leave), so the first page of the site may still come from the cache. Not yet: shortcuts for presets, "+ third parties this page used", permissions and saved logins in Scrub.

### The storage manager

Settings › Sites lists every site with stored data, per persona, sortable by size and last visit, with search and multi-select. This is where "what is taking 3 GB" gets answered and fixed in bulk.

> As built (M4, `crates/renegade-app/src/storage.rs`): a persona's sites are those its history (counted visits) and open tabs know, and those its cookies are set for (`Storage.getCookies`). Each is measured with `Storage.getUsageAndQuota` for each origin Renegade has seen of it, through a tab of the persona; the cookies are counted per site. Sites with no storage and no cookies are not listed. Clearing a selection clears each site's storage and service workers per origin and deletes its cookies (Scrub's commands); its history and site fixes stay. Burners are not listed. Limits: a persona with no tab open is listed from its history without sizes and cannot be cleared until a tab is open in it; an origin of a site Renegade never saw is neither measured nor cleared.

### Engine mapping

Confirmed in [S8](../spikes/S8-site-data.md), except where a row says otherwise.

| Data | Mechanism |
|---|---|
| Local storage, IndexedDB, cache storage, service workers | DevTools protocol `Storage.clearDataForOrigin` with the matching storage types, for each origin of the site |
| Cookies | `Storage.getCookies` lists the persona's cookies; `Network.deleteCookies` deletes each set for the site or a host under it. `Storage.clearDataForOrigin` with `cookies` leaves the cookies set on the origin's parent domain ([S8, Found in M4](../spikes/S8-site-data.md#found-in-m4-a-sites-cookies)) |
| Sizes | `Storage.getUsageAndQuota` |
| HTTP cache | **Per persona only** (D17): `RequestContext::clear_http_cache`. One site's cache cannot be cleared on stock CEF: `Clear-Site-Data: "cache"` works only on real network responses, not on answers made by Renegade or by DevTools. For "this site", Scrub reloads bypassing the cache, with the cache disabled for the site's tabs until the reload completes. The panel says "Cache (all sites in this persona)" when the user ticks the full clear. No per-site cache size exists |
| Never cache | `Network.setCacheDisabled` on that site's tabs |
| Permissions | Renegade's own permission table (Renegade answers permission requests itself) |
| Site fixes, logins, history | Renegade's own stores. Chromium's own `History` database records nothing: switched off per persona (D50, [S8](../spikes/S8-site-data.md#found-in-m4-chromiums-own-history)) |

Because each persona is its own storage directory, "this persona" versus "all personas" is just which engine contexts the calls go to.

### Acceptance

- One click on Scrub with the default preset empties a fixture site's local storage, IndexedDB, cache storage and service worker, leaves its cookie, and reloads bypassing the HTTP cache.
- "Sign out" removes the cookie and nothing else.
- Scrubbing in one persona leaves the same site's data in another persona intact; "all personas" clears both.
- "Scrub on close" fires when the last tab of the site closes, not before.
- The storage manager's size for a fixture site matches what the fixture wrote, within rounding.

### Where the acceptance stands (end of M4)

| Item | Status | Evidence |
|---|---|---|
| One click with the default preset empties storage, IndexedDB, cache storage and the service worker, keeps the cookie, reloads past the cache | ✔ | `scrub_clears_the_sites_origins_in_the_tabs_persona_then_reloads`; live on `tests/scrub/` (PR 55) |
| "Sign out" removes the cookie and nothing else | ✔ | `presets_clear_what_they_say`; the parent domain's cookies too (S8, "Found in M4"), live (PR 55) |
| Scrubbing in one persona leaves another's data; "all personas" clears both | ✔ in tests, hand check | One persona: S8 and the per-tab DevTools session (PR 55). All personas: `scrub_rules_presets_and_all_personas` (PR 114), through a tab of each persona; a persona with no tab open is skipped and named. Live: hand check |
| "Scrub on close" fires at the site's last tab, not before | ✔ in tests, hand check | `scrub_rules_presets_and_all_personas` (PR 114) |
| The storage manager's size for a fixture site matches what it wrote | Hand check | `the_storage_manager_measures_each_site_of_a_persona_and_clears_a_selection` (PR 111) adds up `Storage.getUsageAndQuota` answers; the sizes themselves are S8's (a 200 KB IndexedDB value is stored as 11 KB, so "what it wrote" means its usage as Chromium counts it). Live against `tests/scrub/`: hand check |

---

## Part 2: the vault

### Promise

Coming back to a site is easy: Renegade remembers the login, knows which account belongs to which persona, and fills forms with saved details. Nothing surprising; this should feel like the good parts of every password manager.

### What it stores

| Item | Fields |
|---|---|
| **Login** | site, username, password, the persona it was used in, notes, created, last used |
| **Identity** | name, e-mail, phone, postal address. Real details, for filling forms the user chooses to fill |
| **Card** (later than M5) | holder, number, expiry. Never the security code |
| **One-time code seed** (later) | TOTP secret per login |

### Protection

- Each record is encrypted with ChaCha20-Poly1305 (a random nonce each time, the record's id as associated data) under a random 256-bit **vault key** (D61).
- The vault key is wrapped under a secret the OS keystore keeps (Windows Credential Manager with DPAPI, D60; later macOS Keychain, the Secret Service on Linux), so the vault opens with the OS login and no extra prompt.
- An optional **master password** adds a second wrap (Argon2id): with one, the keystore's secret and the password are both needed. When set, it is required to open the vault, again after the auto-lock timeout (15 minutes without use), and again to reveal or export passwords.
- The vault is its own file, `vault.db`. Usernames and site names are encrypted too; only record ids and timestamps are in the clear.
- Decrypted values exist in memory only while needed and are zeroed after use (`zeroize`).
- The vault is never read by AI features, never included in recipes, never sent anywhere.

### Saving

- After a successful sign-in (form submitted, navigation followed, no error state detected), Renegade offers **Save** in a small, non-blocking bar. Also **Update** when a known login is used with a new password, and **Never for this site**.
  - How it is detected: the vault's part of the page agent (`crates/renegade-vault/src/agent.js`) sends the username and password when a form with a filled-in password field is submitted, or, on a page without a form, when a button next to one is clicked or Enter is pressed in a field. On a change or sign-up form the password is the last password field's (the new one); the username is the field marked `autocomplete="username"` or `email`, or else the last text field before the password. The sign-in worked when, within a minute, the tab's next page shows no password field a second after it loads, or the frame the form was in loses its password fields within ten seconds without a new page. A new page that still shows a password field is a failed sign-in: nothing is offered.
  - The site and origin are the frame's committed address, never what the page says; a sign-in in a frame of another site than the tab's page is not offered. A login the vault already has with the same password offers nothing.
  - The vault is the only asker (D90): Chromium's own password manager (`credentials_enable_service`, its leak check `profile.password_manager_leak_detection`), address autofill (`autofill.profile_enabled`) and card autofill (`autofill.credit_card_enabled`) are off on every request context (`crates/renegade-engine-cef/src/quiet.rs`), so none of their save bubbles shows and Chromium stores no login, address or card.
  - The bar is a pane under the tabs, like the Shield panel, and takes no focus; it stays until it is answered or the tab closes. "Never for this site" is kept in `renegade.db` (`vault_site`).
  - Known limit: a sign-in split over two pages (the username first, then the password) is saved without the username.
- The login is tagged with the persona it was used in; a burner's logins are tagged with none.
- A password generator is offered on sign-up and change-password fields: length and character classes adjustable, strong by default.
  - How: a form asks for a new password when one of its password fields is marked `autocomplete="new-password"`, or it has two password fields or more (a sign-up form with a confirmation, a change form). A login field of such a form gets "Suggest a strong password" as the first row of its list, on any site, saved logins or not. A pick puts the password in the form's new-password fields: those marked `new-password`, or else all of them but the first of three or more (a change form's current password); the username is left alone and nothing is sent. The save offer after the sign-up keeps it, as any other sign-in.
  - The password: 20 characters by default, from lower and upper case, digits and the symbols `! # $ % & * + - . : = ? @ ^ _ ~` (78 characters: about 125 bits), each drawn uniformly from the system's random source (`ring`), and drawn again until every class chosen is in it. Settings › Vault sets the length (8 to 64) and the classes (one at least); the setting is `vault.generator`.
  - Known limit: a sign-up form with a single password field and no `new-password` mark is taken for a sign-in form, and gets no suggestion.

### Filling

- Focusing a login field shows matching logins in a small dropdown under the field. Choosing one fills it. With a single match, a setting allows filling on page load.
- **Persona first.** The login used in this persona on this site is at the top. A login from another persona is offered below with "Open in *that persona*" next to it, which is usually what the user actually wants.
- **One-click return.** Visiting a site signed out, in a persona that has a login for it, shows "Sign in as *name*" in the address bar: fill and submit in one click.
- Saved identities fill address and contact forms through the same dropdown, field by field visible before submit.
  - How: an identity is a label ("Home"), first and last name, e-mail, phone, street, city, postcode, region and country, added and deleted in Settings › Vault (each one line of 256 characters at most, a label and one detail at least). It is a vault record of kind `identity`, sealed like a login (its kind is in the associated data, so it never opens as a login). A field of the top frame that asks for a name, e-mail, phone or address part, by its `autocomplete` token (`given-name`, `email`, `postal-code`, `address-level2`…, a `shipping` or `billing` section included) or else by its name or id (`first_name`, `zip`, `city`…), lists the saved identities. A pick runs `crates/renegade-vault/src/contact.js` in the top frame: it fills each shown text field and select of the form (or of the nearest element around the field holding another field) with the detail it asks for, a country select by the option's value or text, and leaves alone what is hidden, off-screen, zero-sized or transparent, card and password fields, and anything it cannot name. It sends nothing.
  - Not yet: editing saved details in place (delete and add again), a second street line, the persona's fictional details as an option (personas.md).
- How it works (D62): the vault's part of the page agent says when a login field of the top frame (a password field, or a text or e-mail field beside one) takes or loses the keyboard, and where it is. The app lists the site's logins in the address bar's list window, under the field: the tab's persona's first, then logins of no persona, both by last use, then other personas' with an **Open in *persona*** part that moves the tab to that persona; a burner's tab gets no persona's first. A click fills: the app runs `crates/renegade-vault/src/fill.js` in the tab's top frame with the origin the tab showed. The script fills the username (the field marked `username` or `email`, or the last text field before the password) and the password, and returns what it did. A login's origin shows in its row where it is not the page's. For a moment after a fill, the fields taking the keyboard list nothing. A click on the list deactivates the window, so the field and the window lose the keyboard before the click's pick arrives: hiding the list keeps its rows, as the address bar's do, until the next rows or a pick (D115).
- "Sign in as" is a button in the top bar, shown when a page of the site asks for a password a second after loading; it uses the persona's login there that was used last (one of no persona if the persona has none).
- Not built yet: the opt-in single-match fill on page load, the arrow keys in the list (it takes clicks only), filling a form inside a frame of the same site, the clipboard (there is no reveal or copy yet).

Safety rules, none optional:

- Fill only on the exact site the login was saved for (registrable domain match; exact origin preferred and shown when it differs).
- Never fill a field that is hidden, off-screen, zero-sized or inside a cross-site frame.
- Never fill without a user gesture, except the opt-in single-match setting, and never in a cross-site frame even then.
- Warn on look-alike domains: a site whose name is one edit away from a saved one gets no fill and a visible warning. One edit: a character added, removed or changed, or two next to each other swapped, in the registrable domain. Look-alike letters from other scripts (homoglyphs) are not caught yet. The warning is a pane under the tabs while the page shows.
- Passwords are never placed on the clipboard without the user asking; a copied password is cleared from the clipboard after a short time.

### Import, export, health

- **Import** from CSV exports of Chrome, Edge, Firefox, Bitwarden and 1Password.
- **Export** to an encrypted file, or to CSV after the master password (or an OS authentication prompt).
- **Health view:** reused and weak passwords, found locally. A breach check against a public k-anonymity range service is available and **off by default**, because it is a network call ([ARCHITECTURE §12](../ARCHITECTURE.md#12-what-renegade-itself-sends-over-the-network)).
- How (D63), all in Settings › Vault:
  - Import reads a CSV by its header row: the address (`url`, `login_uri`, `website`), the username (`username`, `login_username`), the password (`password`, `login_password`) and the notes. Bitwarden's rows other than logins, the second and later addresses of a Bitwarden login, and rows without an address that is a web site or without a password are left out. The site of each login is the registrable domain of its address; it belongs to no persona. A Renegade file asks for its passphrase. Files of up to 16 MB.
  - Export writes Renegade's encrypted file (a passphrase chosen for it) or a CSV in Chrome's columns (only with a master password set) to the Downloads folder, and says where.
  - The master password is set, changed and removed there (8 characters at least), and the vault locked and unlocked. A locked vault lists one row under a login or contact field, "The vault is locked", which opens Settings.
  - Health lists the logins whose password another login uses too, and the weak ones: shorter than 8 characters, or under about 50 bits as a random draw from the kinds of characters it has (lower case, upper case, digits, the rest). No passwords are shown.
  - The breach check (D64), with its switch on (off by default): Check passwords also sends the first five hex characters of each password's SHA-1 to api.pwnedpasswords.com and marks the logins whose full hash the answer lists, with the count. The page asks again every second for a minute while answers come; one that fails is counted and said.
  - Not built yet: a list of common passwords for the weak test, revealing a password.
- From another browser on this computer (D156; Settings › Import and the welcome page, [tabs-and-omnibox.md](tabs-and-omnibox.md#bookmarks) for the profiles and the other kinds), only on the user's click, nothing sent anywhere:
  - What is read: Chromium's `Local State` (`os_crypt.encrypted_key`), `Network/Cookies` and `Login Data` (rows not marked "never"); Firefox's `cookies.sqlite` (the default container's), `logins.json` and `key4.db`. Each database from a copy in the temp folder, removed when done; a file the running browser holds shut (Chromium's cookies) says to close that browser.
  - Chromium's key: `DPAPI` and the key, opened with `CryptUnprotectData` for this Windows user, no prompt. A value starting `v10` is AES-256-GCM (12-byte nonce, then ciphertext and tag); from the cookies database's version 24 its first 32 bytes are the host's SHA-256 and are dropped. A value starting `v20` is under the app-bound key (Chrome 127 on, Edge too) and only the browser's elevated service opens it: counted, never read, and never worked around. A value with no prefix is DPAPI's own (before Chrome 80).
  - Firefox's key: `key4.db`'s `metaData` row `password` gives the global salt and a check sealed with PBES2 (PBKDF2-HMAC-SHA256 of SHA-1(salt + password), AES-256-CBC; the 14-byte IV takes NSS's `04 0e` in front); it opens to `password-check` only when no primary password is set. Then `nssPrivate`'s `a11` opens the same way to the key, and each login's DER (key id, cipher and IV, ciphertext) opens with Triple DES or AES-256-CBC. With a primary password: nothing read, and the reply says to export a CSV from Firefox. Older stores (key3.db, SHA-1 and Triple DES PBE) are not read: their CSV too.
  - Where it goes: **sign-ins** (cookies not expired, host or domain, path, secure, HttpOnly, SameSite and expiry kept; session cookies stay session cookies) into the chosen persona's jar through `Engine::set_cookies`, which opens the jar if no tab has and sets each with CEF's cookie manager, then writes the jar to disk. **Passwords** into the vault as a CSV's rows are (the site is the address's registrable domain; no persona; duplicates left out). Protected ones are counted: "Google Chrome protects its sign-ins (n cookies), so they stay there: sign in again in Renegade", and for passwords the browser's own export steps (chrome://password-manager/settings, edge://settings/passwords, brave://, about:logins) and Settings › Vault's CSV import.
  - Secrets: in `Zeroizing` buffers while decrypted; `Cookie` and `Login` zeroize on drop and print no value in `Debug`; CEF's cookie strings are its own. The log says counts and the browser's name only.
  - Not imported: autofill addresses and cards (the vault keeps the user's own identity, typed in Settings, and no cards).

### Passkeys

The engine's built-in WebAuthn support with the platform authenticator (Windows Hello, Touch ID) works from the start. Renegade acting as its own passkey provider, with passkeys in the vault, is a later item.

### Data

`vault.db`:

| Table | Columns |
|---|---|
| `item` | id, kind, site_hash, blob (encrypted record), created, updated, last_used |
| `meta` | the vault id (names the keystore entry), the wrapped vault key, the master password's Argon2id cost and salt. The schema version is SQLite's `user_version` |

`site_hash` is a keyed hash of the site, so lookups do not need to decrypt every record and the file does not list sites in the clear.

`renegade.db` holds only non-secret links: `persona_site.account_label` and "never save for this site" (`vault_site.never_save`, by registrable domain).

### Acceptance

- A login saved on a fixture site is offered on the next visit and fills correctly; `vault.db` contains neither the username nor the site name in clear text.
- A login saved in persona A is offered first in A; in persona B it appears with "Open in A".
- No fill happens into a hidden field, a cross-site frame, or a look-alike domain fixture.
- With a master password set, export and reveal require it; without the OS keystore entry the vault cannot be opened.
- Importing a Chrome CSV fixture yields the same number of logins, deduplicated.
- "Sign in as" on a signed-out fixture fills and submits in one click.
- `renegade-vault` tests run with a fake keystore and no network.

### Where the acceptance stands (end of M5)

"Browser page" means a page in `tests/agent/` run in Chromium with the vault's own scripts (tests/agent/README.md). "Hand check" means the item is built and tested without the engine, and waits for the owner's check in the debug build at the end of M5.

| Item | Status | Evidence |
|---|---|---|
| A login saved on a fixture site is offered on the next visit and fills; `vault.db` holds neither username nor site in clear | ✔, hand check | `a_saved_login_comes_back_and_the_file_holds_no_site_or_username` (renegade-vault); `a_sign_in_that_worked_is_offered_and_saved_with_its_persona`, `a_pick_fills_only_on_the_logins_site`; browser pages `vault.html` (sign-in caught) and `fill.html` (filled). The whole round in Renegade is the owner's check |
| Saved in persona A: first in A; in B with "Open in A" | ✔ | `the_list_puts_the_personas_login_first_and_offers_the_others_in_theirs` |
| No fill into a hidden field, a cross-site frame or a look-alike domain | ✔ | Hidden, off-screen, zero-sized and transparent fields: `fill.html`; frames: `cross_site_frames_and_never_sites_are_not_offered` (and the fill runs in the top frame only, D62); look-alikes: `a_look_alike_site_lists_nothing_and_is_warned_about`, `look_alikes_are_one_edit_away` |
| With a master password, export and reveal need it; without the keystore entry the vault does not open | ✔ in part | Export: `a_chrome_export_imports_deduplicated_and_exports_behind_the_master_password`, `settings_import_export_and_check_the_vault` (D63). Keystore: `the_vault_does_not_open_without_its_keystore_entry`, and Credential Manager itself in `a_secret_goes_into_credential_manager_and_comes_back`. **Not** reveal: Renegade shows no saved password anywhere yet, so there is nothing to guard. When reveal is built, it asks for the master password the way export does |
| A Chrome CSV fixture imports the same number of logins, deduplicated | ✔ | `a_chrome_export_imports_deduplicated_and_exports_behind_the_master_password`, `each_managers_export_is_read_by_its_header` (`tests/fixtures/vault/`). A row with no web address is left out and counted |
| "Sign in as" on a signed-out fixture fills and submits in one click | ✔, hand check | `a_page_asking_for_the_password_offers_sign_in_as_the_personas_login`; `fill.html` ("Sign in as": filled and sent). In Renegade: the owner's check |
| `renegade-vault` tests run with a fake keystore and no network | ✔ | `MemoryKeystore`; the crate has no network code (the breach check's fetch is the app's, D64) and runs in CI's Linux job without CEF |

Also built in M5 and covered by tests, with no acceptance item of their own: the password generator (`passwords_have_the_length_and_every_class_asked_for`), identities and form filling (`a_contact_field_lists_the_saved_details_and_a_pick_fills_them`, browser page `contact.html`), the health view (`reused_and_weak_passwords_are_found`), account names from the vault (`a_login_the_vault_saves_names_the_account_before_any_page_hint`, PR 102), the breach check (PR 109, off by default). Open before the repository is public: the external review of the crypto and the fill rules (the M5 exit).
