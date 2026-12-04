# Android app

> M13, D151. The engine is GeckoView ([S11](../spikes/S11-android-engine.md)); the features are the desktop's Rust crates, through `crates/renegade-ffi` (UniFFI). This spec covers what is built: tabs in personas, an address bar, Shield's request verdicts, the vault and the packs' seed copies (D154 for personas and the vault).

## What it does

- **Tabs** under an address bar, each a `GeckoSession` in its persona's jar. Links from other apps (`http`, `https`) open in the showing tab. A load asked for before the built-in extension is ready waits for it: allowing the extension in private browsing reloads it, and a load started meanwhile was lost. The app's Kotlin is split by concern: `MainActivity.kt` (tabs, the bar, the switcher), `Personas.kt`, `ShieldBridge.kt`, `Logins.kt` and `VaultKeystore.kt`.
- **Personas** (personas.md). A tab's session has `contextId = persona_storage_name(id)`: one cookie and storage jar per persona (cookies, localStorage and IndexedDB seen apart on the emulator; the cache, service workers and HSTS ⚠, S11). The first persona is made at first start (`new_persona`, id `tabs`, named after its character); the kept ones are `<files>/personas.json`, app-private. The **persona chip** left of the address bar shows the tab's persona (its colour and name, and the number of tabs) and opens the switcher:
  - the open tabs, each with its persona's colour; tapping one shows it;
  - **New tab as…** any persona, **+ New persona**, or **⚡ Burner (leaves nothing)**;
  - **Move this tab to…** another persona or a burner: a new session in that jar loads the same address and takes the tab's place;
  - **Close this tab** (the last one is replaced by a new tab in the first persona).
- **Burners** are private sessions (`usePrivateMode`) with a `contextId` of their own: their data stays in Gecko's memory and is gone with their last tab; two burners never share. The persona is kept only in memory, and its visits and titles are not recorded in the history. The built-in extension is allowed in private browsing, so Shield and the vault work there.
- **The vault** (site-data-and-vault.md, D60, D154): `<files>/vault.db`, opened only after the user unlocks and closed when the app goes to the background. Its secret is encrypted with an AES-GCM key in the Android Keystore that works for 30 seconds after the user authenticates (a strong biometric or the device's PIN, pattern or password: `BiometricPrompt` from Android 11, the confirm-credential screen before). The encrypted secret is `<files>/vault/<vault id>.key`. Without a screen lock the vault cannot open; removing the lock invalidates the key, and the vault file is kept but no longer opens. No master password on Android.
  - **Page side.** The built-in extension runs the desktop's own `agent.js` and `fill.js` (crates/renegade-vault) as a content script in every frame at `document_start`, in the extension's world, which the page's scripts cannot reach. It talks to the app through native messaging from content (`nativeMessagingFromContent`, app `vault`), on each tab's session. Kotlin hands every message to `hear_vault` (Rust, bounded as on the desktop) and takes the site from the frame's address as Gecko reports it, never from the page; frames inside a page are ignored.
  - **Filling.** A login field of the top frame takes the keyboard → a bar under the page lists the site's logins (the tab's persona's first, at most three) or offers **Unlock**. The extension's question waits; tapping a login answers it, and `fill.js` fills the form if the frame still shows the origin the login was picked on. ✕ or a fill keeps the bar away until the tab's next page. Sign-up and contact fields are not offered.
  - **Saving.** A form with a password is sent; when the page (the same or the next) shows no password field within a minute, the bar offers **Save** (or **Update** for a changed password; nothing if the vault has it). Saving unlocks first if needed; a burner's login is saved with no persona.
  - Passwords never go to logs, intents or storage a page can read; the pending sign-in is dropped when the app goes to the background. `allowBackup` is off.
- **The address bar** ranks its list with the desktop's history and habit (`AddressBar`, renegade-nav), kept in `<files>/renegade.db`. Enter or Go loads what was typed: an address as is, a name with a dot as `https://`, anything else as a search with the `search` pack's default engine. Picking a row loads its address. Visits, titles and time on screen are recorded as on the desktop, in the persona `tabs`; the history is saved when the app goes to the background.
- **Shield, layer 1.** A built-in WebExtension (`android/app/src/main/assets/extension/`, MV2, id `shield@renegade`) listens to `webRequest.onBeforeRequest` with `blocking` for every `http(s)` request, and asks the app through native messaging (`runtime.sendNativeMessage("renegade", …)`). Kotlin passes the request to `Shield.check` and answers with the verdict:
  - **block**: the request is cancelled;
  - **stand-in**: redirected to a `data:` URL holding the stand-in;
  - **rewrite**: redirected to the cleaner address, and `onBeforeSendHeaders` sets the referrer, adds `Sec-GPC: 1` and drops the `Cookie` header when the verdict says so.
  
  Kotlin answers with the verdict as a JSON string: GeckoView's bridge refuses a `JSONObject` as a reply ("Invalid event data for callback"). If the app does not answer, the request goes through: a page that loads is better than one that breaks (rule 7).
- **Filter lists.** The lists the `lists` pack turns on by default are fetched once from their publishers (or the pack's mirrors) into `<files>/lists/` and compiled; the compiled engine is cached there (renegade-shield's `Lists`). Until they are ready, nothing is blocked. The `shield-core` pack's stand-ins are loaded with them.
- **Packs.** Each pack file is read from the installed version (`Packs.files`, checked against the pack key) or else from the seed copy the APK carries: the repository's `packs/` folder is the APK's assets, unchanged. A damaged installed version is rolled back.
- **Nothing phones home** (rule 10): no crash reporter and no telemetry delegate are set, and Safe Browsing is off (`ContentBlocking.SafeBrowsing.NONE`). The app's own connections are the filter lists, as on the desktop (ARCHITECTURE §12). ⚠ Gecko's own background requests (Remote Settings, captive-portal and connectivity checks) wait for an idle capture on a device.

## Build

`android/` is a Gradle project (AGP 9.5, Gradle 9.9 through the wrapper, GeckoView 161 from `maven.mozilla.org`, JNA for UniFFI). `preBuild` runs two tasks, from the repository root:
1. `cargoNdk`: `cargo ndk` builds `renegade-ffi` in the release profile for `arm64-v8a` and `x86_64` (API 26) into `app/build/rust/jniLibs` (a debug `adblock` is about a thousand times slower);
2. `uniffiBindgen`: the Kotlin bindings, generated from the built library into `app/build/rust/kotlin`, so they always match it;
3. `vaultScripts`: `extension/vault-lib.js` in `app/build/rust/assets`, made from crates/renegade-vault's `agent.js` and `fill.js`, so the extension runs the desktop's own.

Needs: JDK 17 or later (`JAVA_HOME`), the Android SDK (`ANDROID_HOME`; platform `android-37.2` and NDK `29.0.14206865`, which AGP fetches if the licences are accepted), `cargo install cargo-ndk`, and `rustup target add aarch64-linux-android x86_64-linux-android`. On Windows the binding generator links a host library, so the MSVC environment must be loaded (a Developer PowerShell) or it fails with LNK1181. The commands are in AGENTS.md.

The debug APK carries both ABIs (about 420 MB, mostly GeckoView); a per-ABI split comes with releases.

## Not yet

- Persona identities: the fingerprint answers and the character's identity scripts (`carried`) need the FFI first; Personas › manage (rename, delete) and account names.
- The vault's own page: the list, editing, import and export, the generator; "Sign in as"; frames' sign-ins.
- Links that open a new window, tabs kept across restarts, the Shield pane, the page ledger and the ladder (Shield's pause is in the FFI, not yet in the UI).
- Layer 2 and 3: cosmetic rules, scriptlets and body filtering (`filterResponseData`) need FFI additions first.
- Pack updates over the network and list refreshes: the seed copies and first fetch only.
- Inline completion in the address bar (`Suggestions.inline` is ignored).

## ⚠ To check on a device

- That a blocking listener returning a promise holds every request, and the round trip's cost per request (S11); the fallback is `adblock` as WebAssembly inside the extension.
- That a `webRequest` redirect to a `data:` URL is accepted for every resource kind (seen working for scripts on the emulator).
- The idle capture above.
- `contextId` isolation for the HTTP cache, service workers and HSTS (S11); cookies, localStorage and IndexedDB are seen apart.
- A biometric unlock on a phone (the emulator checked the PIN).

## Acceptance

- [x] `gradlew assembleDebug` builds the APK, with the Rust library and its bindings, from a clean checkout.
- [x] On an emulator (Android 15, x86_64): a page loads, and the requests the lists block are cancelled. On speedtest.net, 8 ad and tracker requests were blocked and Google's ad tag and tag manager answered with stand-ins (`data:` redirects); the page worked. Logcat with `adb shell setprop log.tag.Renegade DEBUG` names each.
- [x] The address bar's list shows a page again when its name is typed, once it is a habit (two visits picked from the bar, as on the desktop).
- [ ] Nothing leaves the device while idle (tests/hand-check.md).
- [x] Two personas signed in to one test page at once (`tests/android/sign-in.html`): each tab shows its own name in its cookie, localStorage and IndexedDB, after switching and reloading (emulator).
- [x] A burner starts empty, and after its tab closes the name it signed in with is in none of the app's files (`run-as … grep -r`, emulator).
- [x] After a sign-in the bar offers to save; Save asks for the device credential and keeps the login; after the app went to the background, the login field offers Unlock, the PIN opens the vault, and tapping the login fills both fields (emulator, Android 15). The password is in no logcat line.
