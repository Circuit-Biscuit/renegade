//! Sign-ins (cookies) and saved passwords from another browser (D156), decrypted only where
//! Windows lets any program of this user do it, without a bypass:
//!
//! - Chromium's family keeps both under a key in `Local State` (`os_crypt.encrypted_key`) that
//!   DPAPI protects for this Windows user: a value starting `v10` is AES-256-GCM under it. One
//!   starting `v20` is under the app-bound key (Chrome 127 on, Edge too), which only the
//!   browser's own service opens: those are counted as protected and never read.
//! - Firefox's cookies are plain (`cookies.sqlite`, the default container's); its passwords
//!   (`logins.json`) are under a key in `key4.db`, itself under the primary password. Without
//!   one, the key opens with an empty password; with one, the passwords are protected.
//!
//! Databases are read from temp copies ([`Copy`]), removed afterwards. Secrets stay in memory,
//! zeroized when dropped, and are never logged: only counts are.

use super::{Copy, Source};
use base64::Engine as _;
use renegade_engine::Cookie;
use renegade_vault::transfer::Imported;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use serde_json::Value;
use std::path::Path;
use zeroize::{Zeroize, Zeroizing};

/// What one kind of secret came to. No `Debug`: the items are secrets.
pub struct Found<T> {
    pub items: Vec<T>,
    /// Those Renegade cannot read: the app-bound key's, or Firefox's under a primary password.
    pub protected: usize,
}

impl<T> Default for Found<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            protected: 0,
        }
    }
}

/// Microseconds from 1601 (Chromium's clock) to 1970.
const EPOCH_1970: i64 = 11_644_473_600_000_000;

/// `source`'s cookies that have not expired by `now` (milliseconds since 1970).
pub fn cookies(source: &Source, now: i64) -> Result<Found<Cookie>, String> {
    if source.firefox {
        return firefox_cookies(&source.dir, now);
    }
    let file = source.dir.join("Network/Cookies");
    let file = if file.exists() {
        file
    } else {
        source.dir.join("Cookies")
    };
    let copy = Copy::open(&file)?;
    let db = copy.connection()?;
    // From version 24, a value starts with the SHA-256 of its host, which is not part of it.
    let version: i64 = (db.query_row("SELECT value FROM meta WHERE key = 'version'", [], |r| {
        r.get::<_, String>(0)
    }))
    .ok()
    .and_then(|v| v.parse().ok())
    .unwrap_or(0);
    let key = chromium_key(&source.dir).ok();
    let now = now * 1000 + EPOCH_1970;
    let sql = "SELECT host_key, name, value, encrypted_value, path, expires_utc, is_secure,
                      is_httponly, samesite, has_expires FROM cookies";
    let mut found = Found::default();
    let mut statement = db.prepare(sql).map_err(|e| format!("its cookies: {e}"))?;
    let mut rows = statement
        .query([])
        .map_err(|e| format!("its cookies: {e}"))?;
    while let Ok(Some(row)) = rows.next() {
        let text = |i| row.get::<_, String>(i).unwrap_or_default();
        let number = |i| row.get::<_, i64>(i).unwrap_or_default();
        let expires = (number(9) != 0).then(|| number(5));
        if expires.is_some_and(|e| e < now) {
            continue;
        }
        let sealed = bytes(row, 3);
        let value = match sealed.is_empty() {
            true => Zeroizing::new(text(2)),
            false => match open_chromium(key.as_ref().map(|k| k.as_slice()), &sealed) {
                Opened::Plain(mut plain) => {
                    let skip = if version >= 24 {
                        32.min(plain.len())
                    } else {
                        0
                    };
                    let value = String::from_utf8(plain[skip..].to_vec()).ok();
                    plain.zeroize();
                    match value {
                        Some(v) => Zeroizing::new(v),
                        None => continue,
                    }
                }
                Opened::Protected => {
                    found.protected += 1;
                    continue;
                }
            },
        };
        found.items.push(Cookie {
            host: text(0),
            name: text(1),
            value: value.to_string(),
            path: text(4),
            secure: number(6) != 0,
            http_only: number(7) != 0,
            // Chromium: -1 not said, 0 none, 1 lax, 2 strict.
            same_site: u8::try_from(number(8) + 1).unwrap_or(0).min(3),
            expires,
        });
    }
    Ok(found)
}

fn firefox_cookies(dir: &Path, now: i64) -> Result<Found<Cookie>, String> {
    let copy = Copy::open(&dir.join("cookies.sqlite"))?;
    let db = copy.connection()?;
    // Containers' cookies (an `originAttributes`) are left out: Renegade's personas are its own.
    let sql = "SELECT host, name, value, path, expiry, isSecure, isHttpOnly, sameSite
               FROM moz_cookies WHERE originAttributes = ''";
    let mut statement = db.prepare(sql).map_err(|e| format!("its cookies: {e}"))?;
    let mut rows = statement
        .query([])
        .map_err(|e| format!("its cookies: {e}"))?;
    let mut found = Found::default();
    while let Ok(Some(row)) = rows.next() {
        let text = |i| row.get::<_, String>(i).unwrap_or_default();
        let number = |i| row.get::<_, i64>(i).unwrap_or_default();
        // Seconds since 1970; milliseconds in newer Firefox.
        let expiry = number(4);
        let expiry = if expiry > 100_000_000_000 {
            expiry
        } else {
            expiry * 1000
        };
        if expiry < now {
            continue;
        }
        found.items.push(Cookie {
            host: text(0),
            name: text(1),
            value: text(2),
            path: text(3),
            secure: number(5) != 0,
            http_only: number(6) != 0,
            // Firefox: 0 none, 1 lax, 2 strict.
            same_site: match number(7) {
                0 => 1,
                1 => 2,
                2 => 3,
                _ => 0,
            },
            expires: Some(expiry * 1000 + EPOCH_1970),
        });
    }
    Ok(found)
}

/// `source`'s saved passwords, those for web sites. An error for Firefox with a primary password
/// set: its passwords come from its CSV export then.
pub fn logins(source: &Source) -> Result<Found<Imported>, String> {
    if source.firefox {
        return firefox_logins(&source.dir);
    }
    let copy = Copy::open(&source.dir.join("Login Data"))?;
    let db = copy.connection()?;
    let key = chromium_key(&source.dir).ok();
    let sql = "SELECT origin_url, username_value, password_value FROM logins
               WHERE blacklisted_by_user = 0";
    let mut statement = db.prepare(sql).map_err(|e| format!("its passwords: {e}"))?;
    let mut rows = statement
        .query([])
        .map_err(|e| format!("its passwords: {e}"))?;
    let mut found = Found::default();
    while let Ok(Some(row)) = rows.next() {
        let sealed = bytes(row, 2);
        if sealed.is_empty() {
            continue;
        }
        let password = match open_chromium(key.as_ref().map(|k| k.as_slice()), &sealed) {
            Opened::Plain(plain) => match String::from_utf8(plain.to_vec()) {
                Ok(p) => Zeroizing::new(p),
                Err(_) => continue,
            },
            Opened::Protected => {
                found.protected += 1;
                continue;
            }
        };
        found.items.push(Imported {
            url: row.get(0).unwrap_or_default(),
            username: Zeroizing::new(row.get(1).unwrap_or_default()),
            password,
            notes: Zeroizing::default(),
        });
    }
    Ok(found)
}

/// Column `i` as bytes: Chromium writes its encrypted values as blobs, but some rows hold them
/// as text, which rusqlite will not read as bytes.
fn bytes(row: &rusqlite::Row, i: usize) -> Zeroizing<Vec<u8>> {
    use rusqlite::types::ValueRef;
    match row.get_ref(i) {
        Ok(ValueRef::Blob(b) | ValueRef::Text(b)) => Zeroizing::new(b.to_vec()),
        _ => Zeroizing::default(),
    }
}

enum Opened {
    Plain(Zeroizing<Vec<u8>>),
    /// Under a key Renegade cannot use, or not readable at all.
    Protected,
}

/// A Chromium value: `v10` under `key`, `v20` app-bound, anything else DPAPI's own (before
/// Chrome 80).
fn open_chromium(key: Option<&[u8]>, sealed: &[u8]) -> Opened {
    let plain = match (sealed.get(..3), key) {
        (Some(b"v10"), Some(key)) => open_gcm(key, &sealed[3..]),
        (Some(b"v10" | b"v20" | b"v11"), _) => None,
        _ => unprotect(sealed),
    };
    plain.map_or(Opened::Protected, Opened::Plain)
}

/// AES-256-GCM: a 12-byte nonce, then the ciphertext and its tag.
fn open_gcm(key: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).ok()?);
    let nonce = Nonce::try_assume_unique_for_key(sealed.get(..12)?).ok()?;
    let mut buffer = Zeroizing::new(sealed[12..].to_vec());
    let length = key
        .open_in_place(nonce, Aad::empty(), &mut buffer)
        .ok()?
        .len();
    buffer.truncate(length);
    Some(buffer)
}

/// The key of the Chromium profile `profile` from its `User Data`'s `Local State`: `DPAPI` and
/// the key, protected for this Windows user.
fn chromium_key(profile: &Path) -> Result<Zeroizing<Vec<u8>>, String> {
    let state = profile.parent().map(|p| p.join("Local State"));
    let text = state.and_then(|s| std::fs::read_to_string(s).ok());
    let json: Value = serde_json::from_str(&text.unwrap_or_default()).unwrap_or_default();
    let encoded = json["os_crypt"]["encrypted_key"].as_str().ok_or("no key")?;
    let wrapped = (base64::engine::general_purpose::STANDARD.decode(encoded))
        .map_err(|_| "an unreadable key")?;
    let protected = wrapped.strip_prefix(b"DPAPI").ok_or("an unknown key")?;
    let key = unprotect(protected).ok_or("Windows did not open its key")?;
    (key.len() == 32)
        .then_some(key)
        .ok_or_else(|| "a key of the wrong size".into())
}

/// `data` opened with DPAPI for this Windows user, never showing a prompt.
fn unprotect(data: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).ok()?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: `input` points into `data`, which outlives the call and is only read; `output` is
    // filled by the call with a buffer of its own.
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 || output.pbData.is_null() {
        return None;
    }
    // SAFETY: on success `output` holds `cbData` bytes that the call allocated with LocalAlloc;
    // they are copied, wiped and freed here, and not used after.
    unsafe {
        let plain = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let kept = Zeroizing::new(plain.to_vec());
        plain.zeroize();
        LocalFree(output.pbData.cast());
        Some(kept)
    }
}

/// Firefox's passwords: `logins.json`, each username and password a DER structure (key id,
/// cipher and IV, ciphertext) under the key from `key4.db`.
fn firefox_logins(dir: &Path) -> Result<Found<Imported>, String> {
    let text = std::fs::read_to_string(dir.join("logins.json")).unwrap_or_default();
    let json: Value = serde_json::from_str(&text).unwrap_or_default();
    let list = json["logins"].as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        return Ok(Found::default());
    }
    let key = firefox_key(dir)?;
    let mut found = Found::default();
    for login in list {
        let open = |field: &str| -> Option<Zeroizing<String>> {
            let sealed = base64::engine::general_purpose::STANDARD
                .decode(login[field].as_str()?)
                .ok()?;
            let plain = open_login(&key, &sealed)?;
            String::from_utf8(plain.to_vec()).ok().map(Zeroizing::new)
        };
        let (Some(username), Some(password)) =
            (open("encryptedUsername"), open("encryptedPassword"))
        else {
            found.protected += 1;
            continue;
        };
        found.items.push(Imported {
            url: login["hostname"].as_str().unwrap_or_default().to_owned(),
            username,
            password,
            notes: Zeroizing::default(),
        });
    }
    Ok(found)
}

/// The DER values in `data` in order, each its tag and contents.
fn der(mut data: &[u8]) -> Option<Vec<(u8, &[u8])>> {
    let mut values = Vec::new();
    while !data.is_empty() {
        let tag = data[0];
        let mut length = usize::from(*data.get(1)?);
        let mut at = 2;
        if length & 0x80 != 0 {
            let bytes = length & 0x7f;
            if bytes == 0 || bytes > 4 {
                return None;
            }
            length = (data.get(2..2 + bytes)?.iter()).fold(0, |n, b| n << 8 | usize::from(*b));
            at += bytes;
        }
        values.push((tag, data.get(at..at.checked_add(length)?)?));
        data = &data[at + length..];
    }
    Some(values)
}

/// The contents of the DER sequence that is all of `data`.
fn sequence(data: &[u8]) -> Option<Vec<(u8, &[u8])>> {
    match der(data)?.as_slice() {
        [(0x30, inside)] => der(inside),
        _ => None,
    }
}

const PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d];
const AES_256_CBC: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2a];
const DES_EDE3_CBC: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x03, 0x07];

/// Firefox's key for its passwords, from `key4.db`: the password check (`metaData`) opened with
/// an empty primary password proves there is none; then the key (`nssPrivate`).
fn firefox_key(dir: &Path) -> Result<Zeroizing<Vec<u8>>, String> {
    let primary = "Firefox's primary password protects its passwords: export them from Firefox \
                   to a CSV file and import that";
    let copy = Copy::open(&dir.join("key4.db"))?;
    let db = copy.connection()?;
    let (salt, check): (Vec<u8>, Vec<u8>) = db
        .query_row(
            "SELECT item1, item2 FROM metaData WHERE id = 'password'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| "its key store is not one Renegade can read")?;
    match open_pbes2(&salt, &check) {
        Some(plain) if plain.as_slice() == b"password-check" => {}
        _ => return Err(primary.into()),
    }
    let wrapped: Vec<u8> = (db.query_row("SELECT a11 FROM nssPrivate", [], |r| r.get(0)))
        .map_err(|_| "its key store has no key")?;
    open_pbes2(&salt, &wrapped).ok_or_else(|| primary.into())
}

/// NSS's PBES2: PBKDF2-HMAC-SHA256 of SHA-1(global salt, empty password), then AES-256-CBC with
/// a 14-byte IV that NSS keeps without its DER header (`04 0e`), which is part of the real IV.
fn open_pbes2(global_salt: &[u8], data: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let top = sequence(data)?;
    let [(0x30, algorithm), (0x04, sealed)] = top.as_slice() else {
        return None;
    };
    let algorithm = der(algorithm)?;
    let [(0x06, PBES2), (0x30, parameters)] = algorithm.as_slice() else {
        return None;
    };
    let parameters = der(parameters)?;
    let [(0x30, kdf), (0x30, cipher)] = parameters.as_slice() else {
        return None;
    };
    let kdf = der(kdf)?;
    let [(0x06, _), (0x30, kdf)] = kdf.as_slice() else {
        return None;
    };
    let kdf = der(kdf)?;
    let [(0x04, salt), (0x02, rounds), ..] = kdf.as_slice() else {
        return None;
    };
    let rounds = (rounds.iter()).fold(0u32, |n, b| {
        n.saturating_mul(256).saturating_add(u32::from(*b))
    });
    let cipher = der(cipher)?;
    let [(0x06, AES_256_CBC), (0x04, iv)] = cipher.as_slice() else {
        return None;
    };
    let password = Zeroizing::new(
        ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, global_salt)
            .as_ref()
            .to_vec(),
    );
    let mut key = Zeroizing::new([0u8; 32]);
    ring::pbkdf2::derive(
        ring::pbkdf2::PBKDF2_HMAC_SHA256,
        std::num::NonZeroU32::new(rounds)?,
        salt,
        &password,
        key.as_mut(),
    );
    let iv = [&[0x04, 0x0e][..], iv].concat();
    decrypt_cbc(AES_256_CBC, key.as_ref(), &iv, sealed)
}

/// A login's field: key id, the cipher with its IV, the ciphertext.
fn open_login(key: &[u8], data: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let top = sequence(data)?;
    let [(0x04, _), (0x30, cipher), (0x04, sealed)] = top.as_slice() else {
        return None;
    };
    let cipher = der(cipher)?;
    let [(0x06, oid), (0x04, iv)] = cipher.as_slice() else {
        return None;
    };
    decrypt_cbc(oid, key, iv, sealed)
}

/// CBC with PKCS #7 padding: AES-256 (a 32-byte key) or Triple DES (the key's first 24 bytes).
fn decrypt_cbc(cipher: &[u8], key: &[u8], iv: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    use cbc::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};
    let mut buffer = Zeroizing::new(sealed.to_vec());
    let length = match cipher {
        AES_256_CBC => cbc::Decryptor::<aes::Aes256>::new_from_slices(key.get(..32)?, iv)
            .ok()?
            .decrypt_padded_mut::<Pkcs7>(&mut buffer)
            .ok()?
            .len(),
        DES_EDE3_CBC => cbc::Decryptor::<des::TdesEde3>::new_from_slices(key.get(..24)?, iv)
            .ok()?
            .decrypt_padded_mut::<Pkcs7>(&mut buffer)
            .ok()?
            .len(),
        _ => return None,
    };
    buffer.truncate(length);
    Some(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::tests::Temp;
    use cbc::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
    use rusqlite::Connection;

    const NOW: i64 = 1_800_000_000_000;

    fn source(dir: &Path, firefox: bool) -> Source {
        Source {
            id: "test:Default".into(),
            name: "Test".into(),
            browser: "Test".into(),
            firefox,
            dir: dir.to_owned(),
        }
    }

    /// `plain` as Chromium's v10: the nonce, then AES-256-GCM's ciphertext and tag.
    fn seal_v10(key: &[u8], plain: &[u8]) -> Vec<u8> {
        let nonce = [7u8; 12];
        let sealing = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).unwrap());
        let mut buffer = plain.to_vec();
        let n = Nonce::assume_unique_for_key(nonce);
        sealing
            .seal_in_place_append_tag(n, Aad::empty(), &mut buffer)
            .unwrap();
        [&b"v10"[..], &nonce, &buffer].concat()
    }

    /// `data` protected with DPAPI for this user, as Chromium's `Local State` keeps its key.
    fn protect(data: &[u8]) -> Vec<u8> {
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptProtectData};
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: as in `unprotect`.
        unsafe {
            let ok = CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut output,
            );
            assert_ne!(ok, 0);
            let sealed = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(output.pbData.cast());
            sealed
        }
    }

    /// A Chromium profile in `temp`, with `Local State` holding `key` the way Chrome does.
    fn chromium_profile(temp: &Temp, key: &[u8]) -> std::path::PathBuf {
        let profile = temp.0.join("User Data/Default");
        std::fs::create_dir_all(profile.join("Network")).unwrap();
        let wrapped = [&b"DPAPI"[..], &protect(key)].concat();
        let state = serde_json::json!({ "os_crypt": {
            "encrypted_key": base64::engine::general_purpose::STANDARD.encode(wrapped)
        }});
        std::fs::write(temp.0.join("User Data/Local State"), state.to_string()).unwrap();
        profile
    }

    #[test]
    fn chromium_v10_cookies_open_and_v20_ones_are_counted() {
        let temp = Temp::new("cookies");
        let key = [3u8; 32];
        let profile = chromium_profile(&temp, &key);
        let db = Connection::open(profile.join("Network/Cookies")).unwrap();
        db.execute_batch(
            "CREATE TABLE meta (key TEXT, value TEXT);
             INSERT INTO meta VALUES ('version', '24');
             CREATE TABLE cookies (host_key TEXT, name TEXT, value TEXT, encrypted_value BLOB,
                 path TEXT, expires_utc INTEGER, is_secure INTEGER, is_httponly INTEGER,
                 samesite INTEGER, has_expires INTEGER);",
        )
        .unwrap();
        let future = (NOW + 1000) * 1000 + EPOCH_1970;
        let past = (NOW - 1000) * 1000 + EPOCH_1970;
        // Version 24: the value comes after the SHA-256 of the host.
        let hashed = [&[9u8; 32][..], b"session-one"].concat();
        let rows: [(&str, &str, Vec<u8>, i64, i64); 4] = [
            (".a.example", "sid", seal_v10(&key, &hashed), future, 1),
            ("b.example", "gone", seal_v10(&key, &hashed), past, 1),
            (
                "c.example",
                "locked",
                [&b"v20"[..], &[0; 40]].concat(),
                future,
                1,
            ),
            ("d.example", "plain", Vec::new(), 0, 0),
        ];
        for (host, name, sealed, expires, has) in rows {
            db.execute(
                "INSERT INTO cookies VALUES (?1, ?2, 'shown', ?3, '/', ?4, 1, 1, 1, ?5)",
                rusqlite::params![host, name, sealed, expires, has],
            )
            .unwrap();
        }
        // Some rows hold their sealed value as text.
        db.execute(
            "INSERT INTO cookies VALUES ('e.example', 't', '', CAST(?1 AS TEXT), '/', ?2, 1, 1,
                                         1, 1)",
            rusqlite::params![[&b"v20"[..], &[b'a'; 40]].concat(), future],
        )
        .unwrap();
        drop(db);
        let found = cookies(&source(&profile, false), NOW).unwrap();
        assert_eq!(found.protected, 2);
        let got: Vec<(&str, &str, Option<i64>, u8)> = (found.items.iter())
            .map(|c| (c.host.as_str(), c.value.as_str(), c.expires, c.same_site))
            .collect();
        assert_eq!(
            got,
            [
                (".a.example", "session-one", Some(future), 2),
                ("d.example", "shown", None, 2)
            ]
        );
        assert!(found.items[0].secure && found.items[0].http_only);
    }

    #[test]
    fn chromium_v10_logins_open() {
        let temp = Temp::new("logins");
        let key = [5u8; 32];
        let profile = chromium_profile(&temp, &key);
        let db = Connection::open(profile.join("Login Data")).unwrap();
        db.execute_batch(
            "CREATE TABLE logins (origin_url TEXT, username_value TEXT, password_value BLOB,
                                  blacklisted_by_user INTEGER);",
        )
        .unwrap();
        let rows: [(&str, Vec<u8>, i64); 3] = [
            ("https://a.example/login", seal_v10(&key, b"hunter2"), 0),
            ("https://b.example/", [&b"v20"[..], &[1; 40]].concat(), 0),
            ("https://never.example/", Vec::new(), 1),
        ];
        for (url, sealed, never) in rows {
            db.execute(
                "INSERT INTO logins VALUES (?1, 'me', ?2, ?3)",
                rusqlite::params![url, sealed, never],
            )
            .unwrap();
        }
        drop(db);
        let found = logins(&source(&profile, false)).unwrap();
        assert_eq!(found.protected, 1);
        assert_eq!(found.items.len(), 1);
        assert_eq!(found.items[0].url, "https://a.example/login");
        assert_eq!(found.items[0].password.as_str(), "hunter2");
    }

    #[test]
    fn firefox_cookies_are_read_but_containers_and_expired() {
        let temp = Temp::new("ffcookies");
        let db = Connection::open(temp.0.join("cookies.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE moz_cookies (originAttributes TEXT, name TEXT, value TEXT, host TEXT,
                 path TEXT, expiry INTEGER, isSecure INTEGER, isHttpOnly INTEGER, sameSite INTEGER);",
        )
        .unwrap();
        let later = NOW / 1000 + 60;
        for (attributes, host, expiry) in [
            ("", ".a.example", later),
            ("^userContextId=1", "b.example", later),
            ("", "c.example", NOW / 1000 - 60),
            ("", "d.example", NOW + 60_000),
        ] {
            db.execute(
                "INSERT INTO moz_cookies VALUES (?1, 'n', 'v', ?2, '/', ?3, 0, 0, 1)",
                rusqlite::params![attributes, host, expiry],
            )
            .unwrap();
        }
        drop(db);
        let found = cookies(&source(&temp.0, true), NOW).unwrap();
        let got: Vec<(&str, Option<i64>)> = (found.items.iter())
            .map(|c| (c.host.as_str(), c.expires))
            .collect();
        let at = |ms: i64| Some(ms * 1000 + EPOCH_1970);
        assert_eq!(
            got,
            [
                (".a.example", at(later * 1000)),
                ("d.example", at(NOW + 60_000))
            ]
        );
        assert_eq!(found.items[0].same_site, 2);
    }

    /// `plain` encrypted in CBC with PKCS #7 padding.
    fn seal_cbc(encryptor: impl BlockEncryptMut, plain: &[u8]) -> Vec<u8> {
        let mut buffer = plain.to_vec();
        buffer.resize(plain.len() + 16, 0);
        let sealed = encryptor.encrypt_padded_mut::<Pkcs7>(&mut buffer, plain.len());
        sealed.unwrap().to_vec()
    }

    /// A DER value.
    fn tlv(tag: u8, contents: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        match contents.len() {
            n if n < 0x80 => out.push(n as u8),
            n => out.extend([0x82, (n >> 8) as u8, n as u8]),
        }
        out.extend_from_slice(contents);
        out
    }

    fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
        tlv(0x30, &parts.concat())
    }

    /// `plain` the way NSS seals it with PBES2 under an empty primary password.
    fn seal_pbes2(global_salt: &[u8], plain: &[u8]) -> Vec<u8> {
        let (salt, rounds, iv14) = ([4u8; 32], 1000u32, [6u8; 14]);
        let password = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, global_salt);
        let mut key = [0u8; 32];
        ring::pbkdf2::derive(
            ring::pbkdf2::PBKDF2_HMAC_SHA256,
            std::num::NonZeroU32::new(rounds).unwrap(),
            &salt,
            password.as_ref(),
            &mut key,
        );
        let iv = [&[0x04, 0x0e][..], &iv14].concat();
        let sealed = seal_cbc(
            cbc::Encryptor::<aes::Aes256>::new_from_slices(&key, &iv).unwrap(),
            plain,
        );
        let pbkdf2_oid = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0c];
        let hmac_oid = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x09];
        let kdf = seq(&[
            tlv(0x06, &pbkdf2_oid),
            seq(&[
                tlv(0x04, &salt),
                tlv(0x02, &rounds.to_be_bytes()),
                tlv(0x02, &[32]),
                seq(&[tlv(0x06, &hmac_oid)]),
            ]),
        ]);
        let cipher = seq(&[tlv(0x06, AES_256_CBC), tlv(0x04, &iv14)]);
        seq(&[
            seq(&[tlv(0x06, PBES2), seq(&[kdf, cipher])]),
            tlv(0x04, &sealed),
        ])
    }

    /// A login's field the way Firefox seals it with Triple DES.
    fn seal_login(key: &[u8], plain: &str) -> String {
        let iv = [2u8; 8];
        let sealed = seal_cbc(
            cbc::Encryptor::<des::TdesEde3>::new_from_slices(&key[..24], &iv).unwrap(),
            plain.as_bytes(),
        );
        let der = seq(&[
            tlv(0x04, &[0xf8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]),
            seq(&[tlv(0x06, DES_EDE3_CBC), tlv(0x04, &iv)]),
            tlv(0x04, &sealed),
        ]);
        base64::engine::general_purpose::STANDARD.encode(der)
    }

    fn firefox_profile(temp: &Temp, check: &[u8]) -> [u8; 24] {
        let (global_salt, key) = ([8u8; 20], [11u8; 24]);
        let db = Connection::open(temp.0.join("key4.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE metaData (id TEXT, item1 BLOB, item2 BLOB);
             CREATE TABLE nssPrivate (a11 BLOB, a102 BLOB);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO metaData VALUES ('password', ?1, ?2)",
            rusqlite::params![&global_salt[..], seal_pbes2(&global_salt, check)],
        )
        .unwrap();
        db.execute(
            "INSERT INTO nssPrivate VALUES (?1, x'f8000000000000000000000000000001')",
            [seal_pbes2(&global_salt, &key)],
        )
        .unwrap();
        drop(db);
        let logins = serde_json::json!({ "logins": [{
            "hostname": "https://a.example",
            "encryptedUsername": seal_login(&key, "me@a.example"),
            "encryptedPassword": seal_login(&key, "correct horse"),
        }, {
            "hostname": "https://b.example",
            "encryptedUsername": "not der",
            "encryptedPassword": "not der",
        }]});
        std::fs::write(temp.0.join("logins.json"), logins.to_string()).unwrap();
        key
    }

    #[test]
    fn firefox_logins_open_without_a_primary_password() {
        let temp = Temp::new("fflogins");
        firefox_profile(&temp, b"password-check");
        let found = logins(&source(&temp.0, true)).unwrap();
        assert_eq!(found.protected, 1);
        assert_eq!(found.items.len(), 1);
        assert_eq!(found.items[0].url, "https://a.example");
        assert_eq!(found.items[0].username.as_str(), "me@a.example");
        assert_eq!(found.items[0].password.as_str(), "correct horse");
    }

    #[test]
    fn a_primary_password_sends_firefox_logins_to_csv() {
        let temp = Temp::new("ffprimary");
        // Sealed under a primary password, the check does not open with an empty one.
        firefox_profile(&temp, b"something else");
        let Err(error) = logins(&source(&temp.0, true)) else {
            panic!("opened under a primary password");
        };
        assert!(error.contains("primary password"), "{error}");
    }
}
