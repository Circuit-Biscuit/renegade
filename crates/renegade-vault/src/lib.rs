//! The vault ([site-data-and-vault.md](../../../docs/specs/site-data-and-vault.md) part 2):
//! logins and identities (saved details for forms) in `profile/vault.db`, each record encrypted
//! under a random vault key.
//!
//! Keys (D61):
//! - The **keystore secret** `S`, 32 random bytes, is the OS keystore's entry for this vault
//!   (D60). Without it the vault does not open.
//! - The **wrap key** `W = HKDF-SHA256(salt: vault id, S ‖ Argon2id(master password))`, or of
//!   `S` alone without a master password. It encrypts the vault key; `meta` keeps the result.
//! - The **vault key** `K`, 32 random bytes. Records are encrypted with ChaCha20-Poly1305 under
//!   `HKDF(K, "record")`, a random nonce each time, the record's id and kind as associated data;
//!   `site_hash` is `HMAC-SHA256(HKDF(K, "site"), site)`. Setting or changing the master password
//!   wraps `K` again and leaves the records alone.
//!
//! Only ids, kinds, timestamps and the keyed site hashes are in the clear.
#![forbid(unsafe_code)]

use ring::{aead, hkdf, hmac, rand::SecureRandom, rand::SystemRandom};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fmt,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::{Zeroize, Zeroizing};

pub mod agent;
pub mod generator;
pub mod transfer;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("vault database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("vault database: {0}")]
    Store(#[from] renegade_store::Error),
    #[error("OS keystore: {0}")]
    Keystore(String),
    #[error("the OS keystore has no key for this vault")]
    NoKeystoreEntry,
    #[error("the OS keystore's key does not open this vault")]
    WrongKeystoreEntry,
    #[error("wrong master password")]
    WrongPassword,
    #[error("the vault is locked")]
    Locked,
    #[error("the vault file is damaged: {0}")]
    Damaged(&'static str),
    #[error("the system's random source failed")]
    Random,
    #[error("import or export: {0}")]
    Import(&'static str),
    #[error("no vault item {0}")]
    NoItem(i64),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Where the secret that opens a vault is kept: the OS keystore in the app (D60), memory in
/// tests. Names are `Renegade vault <id>`; secrets are 32 bytes.
pub trait Keystore {
    fn read(&self, name: &str) -> std::result::Result<Option<Zeroizing<Vec<u8>>>, String>;
    fn write(&self, name: &str, secret: &[u8]) -> std::result::Result<(), String>;
}

/// A keystore in memory, for tests.
#[derive(Default)]
pub struct MemoryKeystore(Mutex<std::collections::HashMap<String, Zeroizing<Vec<u8>>>>);

impl MemoryKeystore {
    /// Forgets every entry, like a profile copied to another OS account.
    pub fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

impl Keystore for MemoryKeystore {
    fn read(&self, name: &str) -> std::result::Result<Option<Zeroizing<Vec<u8>>>, String> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .cloned())
    }
    fn write(&self, name: &str, secret: &[u8]) -> std::result::Result<(), String> {
        let mut entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
        entries.insert(name.to_owned(), Zeroizing::new(secret.to_vec()));
        Ok(())
    }
}

/// A saved login. Its fields are zeroed when it is dropped, and `Debug` leaves the secrets out.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Login {
    /// The registrable domain the login fills on (the fill rules match on it).
    pub site: String,
    /// The exact origin it was saved on, shown when it differs from the page's.
    pub origin: String,
    pub username: String,
    pub password: String,
    /// The persona it was used in, if any.
    pub persona: Option<String>,
    pub notes: String,
}

impl Drop for Login {
    fn drop(&mut self) {
        self.site.zeroize();
        self.origin.zeroize();
        self.username.zeroize();
        self.password.zeroize();
        self.persona.zeroize();
        self.notes.zeroize();
    }
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login")
            .field("site", &self.site)
            .field("persona", &self.persona)
            .finish_non_exhaustive()
    }
}

/// Saved details for address and contact forms: real ones, filled only where the user picks
/// them. Fields are zeroed when dropped; `Debug` shows the label only.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Identity {
    /// What the list calls it ("Home", "Work").
    pub label: String,
    pub given_name: String,
    pub family_name: String,
    pub email: String,
    pub phone: String,
    pub street: String,
    pub city: String,
    pub postcode: String,
    /// State, province or county.
    pub region: String,
    pub country: String,
}

impl Identity {
    fn fields_mut(&mut self) -> [&mut String; 10] {
        [
            &mut self.label,
            &mut self.given_name,
            &mut self.family_name,
            &mut self.email,
            &mut self.phone,
            &mut self.street,
            &mut self.city,
            &mut self.postcode,
            &mut self.region,
            &mut self.country,
        ]
    }

    /// The details as given, trimmed, checked: none longer than 256 characters or with control
    /// characters, a label and one detail at least. `None` otherwise.
    pub fn checked(mut self) -> Option<Self> {
        for field in self.fields_mut() {
            *field = field.trim().to_owned();
            if field.chars().count() > 256 || field.chars().any(char::is_control) {
                return None;
            }
        }
        let details = self.fields_mut().into_iter().skip(1).any(|f| !f.is_empty());
        (!self.label.is_empty() && details).then_some(self)
    }

    fn size(&mut self) -> usize {
        self.fields_mut().iter().map(|f| f.len()).sum()
    }
}

impl Drop for Identity {
    fn drop(&mut self) {
        for field in self.fields_mut() {
            field.zeroize();
        }
    }
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// A login as the vault keeps it. Times are seconds since the Unix epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: i64,
    pub login: Login,
    pub created: i64,
    pub updated: i64,
    pub last_used: Option<i64>,
}

/// What to offer after a sign-in with a username and password on a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    /// No login with that username: save it.
    Save,
    /// The login with that username has another password: update it.
    Update(i64),
    /// The vault has it already.
    Known(i64),
}

/// Argon2id's cost for a new master password: RFC 9106's second recommendation with one lane
/// (64 MiB, three passes), a quarter to half a second on a current PC.
const ARGON2_MEMORY_KIB: u32 = 64 * 1024;
const ARGON2_PASSES: u32 = 3;
/// What `meta` may ask for: a damaged or hostile file must not make opening take minutes or
/// gigabytes, nor drop the cost to nothing.
const ARGON2_MEMORY_RANGE: std::ops::RangeInclusive<u32> = 19 * 1024..=1024 * 1024;
const ARGON2_PASSES_RANGE: std::ops::RangeInclusive<u32> = 2..=10;

/// How long an unlocked vault with a master password stays open without use.
pub const DEFAULT_AUTO_LOCK: Duration = Duration::from_secs(15 * 60);

const MIGRATIONS: &[&str] = &["
    CREATE TABLE item (
        id INTEGER PRIMARY KEY,
        kind TEXT NOT NULL,
        site_hash BLOB NOT NULL,
        blob BLOB NOT NULL,
        created INTEGER NOT NULL,
        updated INTEGER NOT NULL,
        last_used INTEGER
    ) STRICT;
    CREATE INDEX item_site ON item (site_hash);
    CREATE TABLE meta (key TEXT PRIMARY KEY, value BLOB NOT NULL) STRICT;
"];

const LOGIN: &str = "login";
const IDENTITY: &str = "identity";
const KEY_LEN: usize = 32;
type Key = Zeroizing<[u8; KEY_LEN]>;

/// The settings of an Argon2id derivation, the master password's (as `meta` keeps them) or an
/// encrypted export's: memory (KiB), passes, salt.
#[derive(Clone, Copy)]
struct Kdf {
    memory: u32,
    passes: u32,
    salt: [u8; 16],
}

impl Kdf {
    /// The cost new derivations get.
    fn new(salt: [u8; 16]) -> Self {
        Self {
            memory: ARGON2_MEMORY_KIB,
            passes: ARGON2_PASSES,
            salt,
        }
    }

    /// A cost read from a file: refused out of range, so that a damaged or hostile file can
    /// neither hang the start nor weaken the derivation.
    fn checked(memory: u32, passes: u32, salt: [u8; 16]) -> Result<Self> {
        if !ARGON2_MEMORY_RANGE.contains(&memory) || !ARGON2_PASSES_RANGE.contains(&passes) {
            return Err(Error::Damaged("kdf cost"));
        }
        Ok(Self {
            memory,
            passes,
            salt,
        })
    }

    fn to_bytes(self) -> Vec<u8> {
        [
            &self.memory.to_le_bytes()[..],
            &self.passes.to_le_bytes(),
            &self.salt,
        ]
        .concat()
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let damaged = || Error::Damaged("kdf");
        if bytes.len() != 24 {
            return Err(damaged());
        }
        Self::checked(
            u32::from_le_bytes(bytes[..4].try_into().map_err(|_| damaged())?),
            u32::from_le_bytes(bytes[4..8].try_into().map_err(|_| damaged())?),
            bytes[8..].try_into().map_err(|_| damaged())?,
        )
    }

    fn derive(&self, password: &str) -> Result<Key> {
        let params = argon2::Params::new(self.memory, self.passes, 1, Some(KEY_LEN))
            .map_err(|_| Error::Damaged("kdf cost"))?;
        let argon =
            argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
        let mut out = Zeroizing::new([0; KEY_LEN]);
        argon
            .hash_password_into(password.as_bytes(), &self.salt, &mut out[..])
            .map_err(|_| Error::Damaged("kdf"))?;
        Ok(out)
    }
}

pub struct Vault {
    db: Connection,
    id: [u8; 16],
    secret: Key,
    kdf: Option<Kdf>,
    /// The vault key while unlocked.
    key: Option<Key>,
    auto_lock: Duration,
    last_used: Instant,
    random: SystemRandom,
}

impl Vault {
    /// Opens (or creates) the vault at `path`. Without a master password it is unlocked;
    /// with one it stays locked until [`Vault::unlock`].
    pub fn open(path: &Path, keystore: &dyn Keystore) -> Result<Self> {
        let mut db = Connection::open(path)?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.busy_timeout(Duration::from_secs(5))?;
        renegade_store::migrate(&mut db, MIGRATIONS)?;
        let random = SystemRandom::new();

        let Some(id) = meta(&db, "id")? else {
            return Self::create(db, keystore, random);
        };
        let id: [u8; 16] = id.try_into().map_err(|_| Error::Damaged("id"))?;
        let secret = keystore
            .read(&keystore_name(&id))
            .map_err(Error::Keystore)?
            .ok_or(Error::NoKeystoreEntry)?;
        let secret: Key = Zeroizing::new(
            secret[..]
                .try_into()
                .map_err(|_| Error::WrongKeystoreEntry)?,
        );
        let kdf = meta(&db, "kdf")?.map(|k| Kdf::from_bytes(&k)).transpose()?;
        let mut vault = Self {
            db,
            id,
            secret,
            kdf,
            key: None,
            auto_lock: DEFAULT_AUTO_LOCK,
            last_used: Instant::now(),
            random,
        };
        if vault.kdf.is_none() {
            let wrap = vault.wrap_key(None)?;
            vault.key = Some(vault.unwrap_key(&wrap)?.ok_or(Error::WrongKeystoreEntry)?);
        }
        Ok(vault)
    }

    fn create(db: Connection, keystore: &dyn Keystore, random: SystemRandom) -> Result<Self> {
        let mut id = [0; 16];
        let mut secret: Key = Zeroizing::new([0; KEY_LEN]);
        let mut key: Key = Zeroizing::new([0; KEY_LEN]);
        for bytes in [&mut id[..], &mut secret[..], &mut key[..]] {
            random.fill(bytes).map_err(|_| Error::Random)?;
        }
        // The keystore first: a crash between the two leaves an unused keystore entry and a file
        // with no id, which the next start makes again.
        keystore
            .write(&keystore_name(&id), &secret[..])
            .map_err(Error::Keystore)?;
        let vault = Self {
            db,
            id,
            secret,
            kdf: None,
            key: Some(key),
            auto_lock: DEFAULT_AUTO_LOCK,
            last_used: Instant::now(),
            random,
        };
        let wrapped = vault.wrap_vault_key(&vault.wrap_key(None)?)?;
        let tx = vault.db.unchecked_transaction()?;
        tx.execute("INSERT INTO meta VALUES ('wrap', ?1)", [wrapped])?;
        tx.execute("INSERT INTO meta VALUES ('id', ?1)", [&id[..]])?;
        tx.commit()?;
        Ok(vault)
    }

    pub fn has_master_password(&self) -> bool {
        self.kdf.is_some()
    }

    /// How long the vault stays unlocked without use, when it has a master password.
    pub fn set_auto_lock(&mut self, after: Duration) {
        self.auto_lock = after;
    }

    /// Locks a vault with a master password. Without one there would be nothing to ask, so it
    /// stays open.
    pub fn lock(&mut self) {
        if self.kdf.is_some() {
            self.key = None;
        }
    }

    pub fn is_locked(&mut self) -> bool {
        self.expire();
        self.key.is_none()
    }

    pub fn unlock(&mut self, password: &str) -> Result<()> {
        let wrap = self.wrap_key(Some(password))?;
        self.key = Some(self.unwrap_key(&wrap)?.ok_or(Error::WrongPassword)?);
        self.last_used = Instant::now();
        Ok(())
    }

    /// Whether `password` is the master password: asked again before a password is revealed or
    /// exported. True when there is none.
    pub fn check_password(&self, password: &str) -> Result<bool> {
        if self.kdf.is_none() {
            return Ok(true);
        }
        Ok(self.unwrap_key(&self.wrap_key(Some(password))?)?.is_some())
    }

    /// Sets or changes (`Some`) or removes (`None`) the master password. The vault must be
    /// unlocked, and `current` must be the master password it has, if it has one.
    pub fn set_master_password(&mut self, current: &str, new: Option<&str>) -> Result<()> {
        self.key()?;
        if !self.check_password(current)? {
            return Err(Error::WrongPassword);
        }
        let kdf = match new {
            Some(_) => {
                let mut salt = [0; 16];
                self.random.fill(&mut salt).map_err(|_| Error::Random)?;
                Some(Kdf::new(salt))
            }
            None => None,
        };
        let old = std::mem::replace(&mut self.kdf, kdf);
        let result = self.save_wrap(new);
        if result.is_err() {
            self.kdf = old;
        }
        result
    }

    fn save_wrap(&self, password: Option<&str>) -> Result<()> {
        let wrapped = self.wrap_vault_key(&self.wrap_key(password)?)?;
        let tx = self.db.unchecked_transaction()?;
        tx.execute("UPDATE meta SET value = ?1 WHERE key = 'wrap'", [wrapped])?;
        match self.kdf {
            Some(kdf) => tx.execute(
                "INSERT OR REPLACE INTO meta VALUES ('kdf', ?1)",
                [kdf.to_bytes()],
            )?,
            None => tx.execute("DELETE FROM meta WHERE key = 'kdf'", [])?,
        };
        tx.commit()?;
        Ok(())
    }

    /// Saves a new login; returns its id.
    pub fn add(&mut self, login: &Login) -> Result<i64> {
        let key = self.key()?;
        let now = now();
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO item (kind, site_hash, blob, created, updated)
             VALUES (?1, ?2, x'', ?3, ?3)",
            params![LOGIN, site_hash(&key, &login.site), now],
        )?;
        let id = tx.last_insert_rowid();
        let blob = seal_record(&self.random, &key, id, LOGIN, login, login_size(login))?;
        tx.execute("UPDATE item SET blob = ?1 WHERE id = ?2", params![blob, id])?;
        tx.commit()?;
        Ok(id)
    }

    /// Saves new identity details; returns their id.
    pub fn add_identity(&mut self, identity: &Identity) -> Result<i64> {
        let key = self.key()?;
        let size = identity.clone().size();
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO item (kind, site_hash, blob, created, updated)
             VALUES (?1, x'', x'', ?2, ?2)",
            params![IDENTITY, now()],
        )?;
        let id = tx.last_insert_rowid();
        let blob = seal_record(&self.random, &key, id, IDENTITY, identity, size)?;
        tx.execute("UPDATE item SET blob = ?1 WHERE id = ?2", params![blob, id])?;
        tx.commit()?;
        Ok(id)
    }

    /// Every identity, by id, oldest first.
    pub fn identities(&mut self) -> Result<Vec<(i64, Identity)>> {
        let key = self.key()?;
        let rows = self.read::<Identity>(IDENTITY, "", [], &key)?;
        Ok(rows.into_iter().map(|row| (row.0, row.1)).collect())
    }

    /// Replaces a login (with a new password, say).
    pub fn update(&mut self, id: i64, login: &Login) -> Result<()> {
        let key = self.key()?;
        let blob = seal_record(&self.random, &key, id, LOGIN, login, login_size(login))?;
        let changed = self.db.execute(
            "UPDATE item SET site_hash = ?1, blob = ?2, updated = ?3 WHERE id = ?4 AND kind = ?5",
            params![site_hash(&key, &login.site), blob, now(), id, LOGIN],
        )?;
        if changed == 0 {
            return Err(Error::NoItem(id));
        }
        Ok(())
    }

    pub fn delete(&mut self, id: i64) -> Result<()> {
        self.key()?;
        self.db.execute("DELETE FROM item WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Notes that a login was filled.
    pub fn mark_used(&mut self, id: i64) -> Result<()> {
        self.key()?;
        self.db.execute(
            "UPDATE item SET last_used = ?1 WHERE id = ?2",
            params![now(), id],
        )?;
        Ok(())
    }

    /// The logins saved for `site` (a registrable domain).
    pub fn logins_for(&mut self, site: &str) -> Result<Vec<Item>> {
        let key = self.key()?;
        let hash = site_hash(&key, site);
        let mut items = self.read_items(
            "WHERE kind = ?1 AND site_hash = ?2",
            params![LOGIN, hash],
            &key,
        )?;
        // Even a hash collision cannot offer another site's login.
        items.retain(|item| item.login.site == site);
        Ok(items)
    }

    /// What to offer for a sign-in on `site` as `username` with `password`.
    pub fn offer(&mut self, site: &str, username: &str, password: &str) -> Result<Offer> {
        let items = self.logins_for(site)?;
        let Some(item) = items.iter().find(|item| item.login.username == username) else {
            return Ok(Offer::Save);
        };
        Ok(match item.login.password == password {
            true => Offer::Known(item.id),
            false => Offer::Update(item.id),
        })
    }

    /// The sites the vault has logins for, each once, sorted.
    pub fn sites(&mut self) -> Result<Vec<String>> {
        let mut sites: Vec<String> = self
            .logins()?
            .into_iter()
            .map(|item| item.login.site.clone())
            .collect();
        sites.sort();
        sites.dedup();
        Ok(sites)
    }

    /// Adds the logins not in the vault yet, nor earlier in `logins`: the same site, username
    /// and password are one login. Returns how many were added and how many were left out.
    pub fn import(&mut self, logins: &[Login]) -> Result<(usize, usize)> {
        // A digest of each, not the passwords themselves.
        let mut known: std::collections::HashSet<Vec<u8>> = (self.logins()?.iter())
            .map(|item| same_login(&item.login))
            .collect();
        let (mut added, mut skipped) = (0, 0);
        for login in logins {
            if known.insert(same_login(login)) {
                self.add(login)?;
                added += 1;
            } else {
                skipped += 1;
            }
        }
        Ok((added, skipped))
    }

    /// Every login, for an export: only with the master password, if the vault has one.
    pub fn export(&mut self, password: &str) -> Result<Vec<Login>> {
        if !self.check_password(password)? {
            return Err(Error::WrongPassword);
        }
        Ok(self.logins()?.into_iter().map(|item| item.login).collect())
    }

    /// Every login.
    pub fn logins(&mut self) -> Result<Vec<Item>> {
        let key = self.key()?;
        self.read_items("WHERE kind = ?1", params![LOGIN], &key)
    }

    fn read_items(
        &self,
        filter: &str,
        args: impl rusqlite::Params,
        key: &Key,
    ) -> Result<Vec<Item>> {
        let rows = self.read::<Login>(LOGIN, filter, args, key)?;
        Ok((rows.into_iter())
            .map(|(id, login, created, updated, last_used)| Item {
                id,
                login,
                created,
                updated,
                last_used,
            })
            .collect())
    }

    /// The records `filter` (an SQL `WHERE` clause, or nothing) picks that are of `kind`, opened:
    /// id, record, created, updated, last used.
    #[allow(clippy::type_complexity)]
    fn read<T: DeserializeOwned>(
        &self,
        kind: &str,
        filter: &str,
        args: impl rusqlite::Params,
        key: &Key,
    ) -> Result<Vec<(i64, T, i64, i64, Option<i64>)>> {
        let mut statement = self.db.prepare(&format!(
            "SELECT id, blob, created, updated, last_used, kind FROM item {filter} ORDER BY id"
        ))?;
        let rows = statement.query_map(args, |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Vec<u8>>(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get::<_, String>(5)?,
            ))
        })?;
        let mut records = Vec::new();
        for row in rows {
            let (id, blob, created, updated, last_used, found) = row?;
            if found == kind {
                records.push((
                    id,
                    open_record(key, id, kind, blob)?,
                    created,
                    updated,
                    last_used,
                ));
            }
        }
        Ok(records)
    }

    /// The vault key, if unlocked; locks first when the auto-lock time has passed.
    fn key(&mut self) -> Result<Key> {
        self.expire();
        let key = self.key.clone().ok_or(Error::Locked)?;
        self.last_used = Instant::now();
        Ok(key)
    }

    fn expire(&mut self) {
        if self.kdf.is_some() && self.last_used.elapsed() >= self.auto_lock {
            self.key = None;
        }
    }

    fn wrap_key(&self, password: Option<&str>) -> Result<Key> {
        let mut input = Zeroizing::new(Vec::with_capacity(2 * KEY_LEN));
        input.extend_from_slice(&self.secret[..]);
        if let Some(kdf) = &self.kdf {
            let password = password.ok_or(Error::Locked)?;
            input.extend_from_slice(&kdf.derive(password)?[..]);
        }
        Ok(derive(&self.id, &input, b"renegade vault wrap"))
    }

    fn wrap_vault_key(&self, wrap: &Key) -> Result<Vec<u8>> {
        let key = self.key.as_ref().ok_or(Error::Locked)?;
        seal(&self.random, wrap, b"renegade vault key", &key[..])
    }

    /// The vault key, if `wrap` opens it.
    fn unwrap_key(&self, wrap: &Key) -> Result<Option<Key>> {
        let wrapped = meta(&self.db, "wrap")?.ok_or(Error::Damaged("wrap"))?;
        Ok(open(wrap, b"renegade vault key", wrapped)
            .and_then(|plain| plain[..].try_into().ok())
            .map(Zeroizing::new))
    }
}

/// Whether `site` looks like `saved` without being it: one character added, removed or changed,
/// or two next to each other swapped (`examp1e.com`, `exmaple.com` for `example.com`). Such a
/// site gets no fill and a warning (the fill rules).
pub fn looks_like(site: &str, saved: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (site.chars().collect(), saved.chars().collect());
    if a == b || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = (a[start..].iter().rev())
        .zip(b[start..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    // What is left between the common start and end: one character at most on each side, or
    // two swapped (`exmaple.com`).
    let (a, b) = (&a[start..a.len() - end], &b[start..b.len() - end]);
    (a.len() <= 1 && b.len() <= 1) || (a.len() == 2 && a[0] == b[1] && a[1] == b[0])
}

/// SHA-256 of a login's site, username and password, each length first: equal for the same
/// login.
fn same_login(login: &Login) -> Vec<u8> {
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    for part in [&login.site, &login.username, &login.password] {
        context.update(&(part.len() as u64).to_le_bytes());
        context.update(part.as_bytes());
    }
    context.finish().as_ref().to_vec()
}

fn meta(db: &Connection, key: &str) -> Result<Option<Vec<u8>>> {
    Ok(db
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?)
}

fn keystore_name(id: &[u8; 16]) -> String {
    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
    format!("Renegade vault {hex}")
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// HKDF-SHA256 to 32 bytes.
fn derive(salt: &[u8], input: &[u8], info: &[u8]) -> Key {
    let mut out = Zeroizing::new([0; KEY_LEN]);
    let info = [info];
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(input);
    // Neither step can fail for one SHA-256 length of output.
    if let Ok(okm) = prk.expand(&info, hkdf::HKDF_SHA256) {
        let _ = okm.fill(&mut out[..]);
    }
    out
}

fn site_hash(key: &Key, site: &str) -> Vec<u8> {
    let site_key = derive(&[], &key[..], b"renegade vault site");
    hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, &site_key[..]),
        site.as_bytes(),
    )
    .as_ref()
    .to_vec()
}

/// A record's associated data: its id and kind, so that it opens in its own row only.
fn record_aad(id: i64, kind: &str) -> Vec<u8> {
    [
        &b"renegade vault item "[..],
        &id.to_le_bytes(),
        kind.as_bytes(),
    ]
    .concat()
}

fn login_size(login: &Login) -> usize {
    login.site.len()
        + login.origin.len()
        + login.username.len()
        + login.password.len()
        + login.notes.len()
        + login.persona.as_ref().map_or(0, String::len)
}

/// Seals `record` (`size`: its text's length) as record `id` of `kind`.
fn seal_record(
    random: &SystemRandom,
    key: &Key,
    id: i64,
    kind: &str,
    record: &impl Serialize,
    size: usize,
) -> Result<Vec<u8>> {
    // ponytail: serde_json would leave a stale copy behind if it had to grow the buffer; the room
    // it starts with covers any record short of one full of escaped control characters. A writer
    // that zeroes as it grows, if that ever matters.
    let mut plain = Zeroizing::new(Vec::with_capacity(size * 2 + 256));
    serde_json::to_writer(&mut *plain, record).map_err(|_| Error::Damaged("record"))?;
    let record_key = derive(&[], &key[..], b"renegade vault record");
    seal(random, &record_key, &record_aad(id, kind), &plain)
}

fn open_record<T: DeserializeOwned>(key: &Key, id: i64, kind: &str, blob: Vec<u8>) -> Result<T> {
    let record_key = derive(&[], &key[..], b"renegade vault record");
    let plain = open(&record_key, &record_aad(id, kind), blob).ok_or(Error::Damaged("record"))?;
    serde_json::from_slice(&plain).map_err(|_| Error::Damaged("record"))
}

/// ChaCha20-Poly1305 with a random nonce: nonce ‖ ciphertext ‖ tag. The buffer has room for all
/// of it from the start, so no reallocation leaves a copy of the plain text behind.
fn seal(random: &SystemRandom, key: &Key, aad: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0; aead::NONCE_LEN];
    random.fill(&mut nonce).map_err(|_| Error::Random)?;
    let mut buffer = Vec::with_capacity(aead::NONCE_LEN + plain.len() + aead::MAX_TAG_LEN);
    buffer.extend_from_slice(&nonce);
    buffer.extend_from_slice(plain);
    let tag = aead_key(key)
        .seal_in_place_separate_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(aad),
            &mut buffer[aead::NONCE_LEN..],
        )
        .map_err(|_| Error::Damaged("seal"))?;
    buffer.extend_from_slice(tag.as_ref());
    Ok(buffer)
}

/// Decrypts what [`seal`] made; `None` if it was not made with this key and associated data.
fn open(key: &Key, aad: &[u8], sealed: Vec<u8>) -> Option<Zeroizing<Vec<u8>>> {
    let mut sealed = Zeroizing::new(sealed);
    if sealed.len() < aead::NONCE_LEN {
        return None;
    }
    let (nonce, rest) = sealed.split_at_mut(aead::NONCE_LEN);
    let nonce = aead::Nonce::try_assume_unique_for_key(nonce).ok()?;
    let plain = aead_key(key)
        .open_in_place(nonce, aead::Aad::from(aad), rest)
        .ok()?;
    Some(Zeroizing::new(plain.to_vec()))
}

fn aead_key(key: &Key) -> aead::LessSafeKey {
    // A 32-byte key always makes a ChaCha20-Poly1305 key.
    #[allow(clippy::unwrap_used)]
    aead::LessSafeKey::new(aead::UnboundKey::new(&aead::CHACHA20_POLY1305, &key[..]).unwrap())
}

#[cfg(test)]
mod tests;
