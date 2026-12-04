//! Import, export and health (docs/specs/site-data-and-vault.md, "Import, export, health").
//!
//! - **Import** reads the CSV exports of Chrome, Edge, Firefox, Bitwarden and 1Password by their
//!   header row: whichever columns name the address, the username, the password and the notes.
//!   Rows without an address or a password (a Bitwarden note, a card) are skipped.
//! - **Export** writes Chrome's CSV (which the others import), or Renegade's own encrypted file:
//!   the logins as JSON, sealed with ChaCha20-Poly1305 under Argon2id of a passphrase chosen for
//!   the file (D63).
//! - **Health** finds reused and weak passwords, here, with nothing sent anywhere; and, only if
//!   the breach check is on, which passwords a breach list has seen ([`breach_hash`]).

use crate::{Error, Kdf, Key, Login, Result};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use zeroize::Zeroizing;

/// The largest file taken for import: far more than any real vault.
pub const IMPORT_MAX: usize = 16 << 20;

/// A login read from another password manager's export: its address, not yet a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Imported {
    pub url: String,
    pub username: Zeroizing<String>,
    pub password: Zeroizing<String>,
    pub notes: Zeroizing<String>,
}

/// The logins in a CSV export, by its header row. An error if the header names no address or
/// no password column.
pub fn read_csv(text: &str) -> Result<Vec<Imported>> {
    if text.len() > IMPORT_MAX {
        return Err(Error::Import("the file is too large"));
    }
    let mut rows = parse_csv(text.trim_start_matches('\u{feff}')).into_iter();
    let header: Vec<String> = (rows.next().unwrap_or_default().into_iter())
        .map(|name| name.trim().to_lowercase())
        .collect();
    let column = |names: &[&str]| header.iter().position(|h| names.contains(&h.as_str()));
    let url = column(&["url", "login_uri", "website", "web site", "login url"]);
    let username = column(&["username", "login_username", "user name", "login", "email"]);
    let password = column(&["password", "login_password"]);
    let notes = column(&["note", "notes"]);
    let kind = column(&["type"]);
    let (Some(url), Some(password)) = (url, password) else {
        return Err(Error::Import("no address or password column"));
    };
    let field = |row: &[String], i: Option<usize>| -> String {
        i.and_then(|i| row.get(i)).cloned().unwrap_or_default()
    };
    let mut logins = Vec::new();
    for row in rows {
        let row = Zeroizing::new(row);
        // Bitwarden: notes, cards and identities are rows too.
        if kind.is_some() && !matches!(field(&row, kind).as_str(), "" | "login") {
            continue;
        }
        // Bitwarden puts several addresses in one cell, one a line: the first.
        let address = field(&row, Some(url));
        let address = address.lines().next().unwrap_or_default().trim().to_owned();
        let imported = Imported {
            url: address,
            username: Zeroizing::new(field(&row, username).trim().to_owned()),
            password: Zeroizing::new(field(&row, Some(password))),
            notes: Zeroizing::new(field(&row, notes)),
        };
        if !imported.url.is_empty() && !imported.password.is_empty() {
            logins.push(imported);
        }
    }
    Ok(logins)
}

/// RFC 4180: fields split by commas, rows by line breaks, `"` quotes a field (`""` in it is one
/// quote), and a quoted field may hold commas and line breaks. Lenient: a stray quote is kept.
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let (mut row, mut field) = (Vec::new(), String::new());
    let (mut quoted, mut chars) = (false, text.chars().peekable());
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            (true, '"') => quoted = false,
            (true, c) => field.push(c),
            (false, '"') if field.is_empty() => quoted = true,
            (false, ',') => row.push(std::mem::take(&mut field)),
            (false, '\r') => {}
            (false, '\n') => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            (false, c) => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|row| !(row.len() == 1 && row[0].is_empty()));
    rows
}

/// Chrome's CSV, which Chrome, Edge, Firefox, Bitwarden and 1Password all import.
pub fn write_csv(logins: &[Login]) -> Zeroizing<String> {
    fn quote(out: &mut String, text: &str) {
        out.push('"');
        out.push_str(&text.replace('"', "\"\""));
        out.push('"');
    }
    let mut out = Zeroizing::new(String::from("name,url,username,password,note\n"));
    for login in logins {
        for (i, text) in [
            &login.site,
            &login.origin,
            &login.username,
            &login.password,
            &login.notes,
        ]
        .into_iter()
        .enumerate()
        {
            if i > 0 {
                out.push(',');
            }
            quote(&mut out, text);
        }
        out.push('\n');
    }
    out
}

/// Renegade's encrypted export: what the file holds, as JSON.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sealed {
    format: String,
    version: u32,
    memory: u32,
    passes: u32,
    /// Hex, as are `data`'s bytes (nonce ‖ ciphertext ‖ tag).
    salt: String,
    data: String,
}

const FORMAT: &str = "renegade-vault-export";

/// The shortest passphrase an encrypted export takes.
pub const PASSPHRASE_MIN: usize = 8;

/// The logins, sealed under `passphrase` (at least [`PASSPHRASE_MIN`] characters).
pub fn seal_export(logins: &[Login], passphrase: &str) -> Result<String> {
    if passphrase.chars().count() < PASSPHRASE_MIN {
        return Err(Error::Import("the passphrase is too short"));
    }
    let random = SystemRandom::new();
    let mut salt = [0; 16];
    random.fill(&mut salt).map_err(|_| Error::Random)?;
    let kdf = Kdf::new(salt);
    let key = export_key(&kdf, passphrase)?;
    let plain = Zeroizing::new(serde_json::to_vec(logins).map_err(|_| Error::Damaged("export"))?);
    let data = crate::seal(&random, &key, FORMAT.as_bytes(), &plain)?;
    let sealed = Sealed {
        format: FORMAT.into(),
        version: 1,
        memory: kdf.memory,
        passes: kdf.passes,
        salt: hex(&salt),
        data: hex(&data),
    };
    serde_json::to_string_pretty(&sealed).map_err(|_| Error::Damaged("export"))
}

/// The logins of an encrypted export. `None` if `text` is not one; an error if it is but the
/// passphrase does not open it, or its cost is out of range.
pub fn open_export(text: &str, passphrase: &str) -> Option<Result<Vec<Login>>> {
    let sealed: Sealed = serde_json::from_str(text).ok()?;
    if sealed.format != FORMAT {
        return None;
    }
    Some((|| {
        if sealed.version != 1 {
            return Err(Error::Import("a newer export format"));
        }
        let salt: [u8; 16] = unhex(&sealed.salt)
            .and_then(|s| s.try_into().ok())
            .ok_or(Error::Damaged("export salt"))?;
        let kdf = Kdf::checked(sealed.memory, sealed.passes, salt)?;
        let key = export_key(&kdf, passphrase)?;
        let data = unhex(&sealed.data).ok_or(Error::Damaged("export data"))?;
        let plain = crate::open(&key, FORMAT.as_bytes(), data).ok_or(Error::WrongPassword)?;
        serde_json::from_slice(&plain).map_err(|_| Error::Damaged("export"))
    })())
}

fn export_key(kdf: &Kdf, passphrase: &str) -> Result<Key> {
    let derived = kdf.derive(passphrase)?;
    Ok(crate::derive(
        &kdf.salt,
        &derived[..],
        b"renegade vault export",
    ))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// What the health view says about one login: its password is used by other logins too, or
/// is weak.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Health {
    /// How many other logins use the same password.
    pub reused: usize,
    pub weak: bool,
}

/// The health of each login, in order. Weak: shorter than 8, or under about 50 bits as a
/// random draw from the character classes it uses (lower, upper, digits, the rest); a long
/// passphrase of lower-case words passes. ponytail: no dictionary of common passwords; one
/// (from a pack) if the length rule lets too many through.
pub fn health(logins: &[Login]) -> Vec<Health> {
    let mut uses: HashMap<&str, usize> = HashMap::new();
    for login in logins {
        *uses.entry(login.password.as_str()).or_default() += 1;
    }
    (logins.iter())
        .map(|login| Health {
            reused: uses[login.password.as_str()] - 1,
            weak: weak(&login.password),
        })
        .collect()
}

/// The breach check (k-anonymity): a password's SHA-1 in upper-case hex, the form the range
/// service uses. Only its first five characters leave the computer: the service answers with
/// every breached hash that starts with them, and [`breach_count`] looks for the rest here.
pub fn breach_hash(password: &str) -> Zeroizing<String> {
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, password.as_bytes());
    let mut hex = Zeroizing::new(String::with_capacity(40));
    for byte in digest.as_ref() {
        hex.push(char::from(b"0123456789ABCDEF"[usize::from(byte >> 4)]));
        hex.push(char::from(b"0123456789ABCDEF"[usize::from(byte & 15)]));
    }
    hex
}

/// How many times a range answer (lines of `SUFFIX:COUNT`, the suffix being the hash after its
/// first five characters) says `hash` was seen in breaches: 0 if it is not there. Lines that are
/// not that shape are ignored.
pub fn breach_count(range: &str, hash: &str) -> u64 {
    let suffix = hash.get(5..).unwrap_or_default();
    (range.lines())
        .filter_map(|line| line.trim().split_once(':'))
        .find(|(s, _)| s.eq_ignore_ascii_case(suffix))
        .and_then(|(_, count)| count.trim().parse().ok())
        .unwrap_or(0)
}

fn weak(password: &str) -> bool {
    let length = password.chars().count();
    let has = |test: fn(&char) -> bool| password.chars().any(|c| test(&c));
    let classes = [
        (has(char::is_ascii_lowercase), 26.0),
        (has(char::is_ascii_uppercase), 26.0),
        (has(char::is_ascii_digit), 10.0),
        (has(|c| !c.is_ascii_alphanumeric()), 33.0),
    ];
    let alphabet: f64 = classes.iter().filter(|(on, _)| *on).map(|(_, n)| n).sum();
    let bits = length as f64 * alphabet.max(1.0).log2();
    length < 8 || bits < 50.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        let path = format!(
            "{}/../../tests/fixtures/vault/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(path).unwrap()
    }

    fn summary(logins: &[Imported]) -> Vec<(String, String, String)> {
        (logins.iter())
            .map(|l| {
                (
                    l.url.clone(),
                    l.username.to_string(),
                    l.password.to_string(),
                )
            })
            .collect()
    }

    #[test]
    fn each_managers_export_is_read_by_its_header() {
        let expected = |rows: &[(&str, &str, &str)]| -> Vec<(String, String, String)> {
            (rows.iter())
                .map(|(u, n, p)| (u.to_string(), n.to_string(), p.to_string()))
                .collect()
        };
        let chrome = read_csv(&fixture("chrome.csv")).unwrap();
        assert_eq!(chrome.len(), 4);
        assert_eq!(
            summary(&chrome)[..2],
            expected(&[
                (
                    "https://accounts.site.test/login",
                    "ada@site.test",
                    "Pa,ss\"word 1"
                ),
                ("https://shop.test/", "ada", "multi\nline"),
            ])
        );
        assert_eq!(*chrome[0].notes, "a note");
        for (name, count) in [
            ("firefox.csv", 2),
            ("bitwarden.csv", 2),
            ("1password.csv", 2),
        ] {
            let read = read_csv(&fixture(name)).unwrap();
            assert_eq!(read.len(), count, "{name}");
            assert_eq!(
                summary(&read)[0],
                expected(&[("https://site.test/login", "ada@site.test", "s3cret-Pass")])[0],
                "{name}"
            );
        }
        assert!(read_csv("title,secret\nx,y\n").is_err());
        assert!(read_csv("").is_err());
    }

    fn login(site: &str, username: &str, password: &str) -> Login {
        Login {
            site: site.into(),
            origin: format!("https://{site}"),
            username: username.into(),
            password: password.into(),
            persona: None,
            notes: "n,\"q\"".into(),
        }
    }

    #[test]
    fn the_csv_written_reads_back() {
        let logins = [
            login("a.test", "me", "p\"w,1"),
            login("b.test", "you", "x\ny"),
        ];
        let text = write_csv(&logins);
        let read = read_csv(&text).unwrap();
        assert_eq!(
            summary(&read),
            [
                ("https://a.test".into(), "me".into(), "p\"w,1".into()),
                ("https://b.test".into(), "you".into(), "x\ny".into())
            ]
        );
        assert_eq!(*read[0].notes, "n,\"q\"");
    }

    #[test]
    fn an_encrypted_export_opens_with_its_passphrase_only() {
        let logins = vec![login("a.test", "me", "secret pw")];
        let sealed = seal_export(&logins, "a long passphrase").unwrap();
        assert!(!sealed.contains("secret pw") && !sealed.contains("a.test"));
        assert_eq!(
            open_export(&sealed, "a long passphrase").unwrap().unwrap(),
            logins
        );
        assert!(matches!(
            open_export(&sealed, "the wrong one"),
            Some(Err(Error::WrongPassword))
        ));
        assert!(open_export("name,url\n", "x").is_none());
        assert!(seal_export(&logins, "short").is_err());
        let cheap = sealed.replace("\"passes\": 3", "\"passes\": 1");
        assert!(matches!(
            open_export(&cheap, "a long passphrase"),
            Some(Err(_))
        ));
    }

    #[test]
    fn reused_and_weak_passwords_are_found() {
        let logins = [
            login("a.test", "me", "same-Password-1"),
            login("b.test", "me", "same-Password-1"),
            login("c.test", "me", "letmein"),
            login("d.test", "me", "Xk9!vQ2#mL7p"),
            login("e.test", "me", "correct horse battery staple"),
            login("f.test", "me", "12345678"),
        ];
        let health = health(&logins);
        let reused: Vec<usize> = health.iter().map(|h| h.reused).collect();
        let weak: Vec<bool> = health.iter().map(|h| h.weak).collect();
        assert_eq!(reused, [1, 1, 0, 0, 0, 0]);
        assert_eq!(weak, [false, false, true, false, false, true]);
    }

    #[test]
    fn a_breach_range_answer_is_read_for_the_hash_only() {
        let hash = breach_hash("password");
        assert_eq!(hash.as_str(), "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8");
        let range = "0018A45C4D1DEF81644B54AB7F969B88D65:1\r\n1E4C9B93F3F0682250B6CF8331B7EE68FD8:3861493\r\nnot a line\r\n";
        assert_eq!(breach_count(range, &hash), 3861493);
        assert_eq!(breach_count(range, &breach_hash("Xk9!vQ2#mL7p")), 0);
        assert_eq!(breach_count("", &hash), 0);
    }
}
