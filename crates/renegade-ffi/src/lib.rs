//! The feature crates for the mobile apps (M13, D151, D153), through UniFFI: Shield's request
//! verdicts, the packs channel, persona storage names, the vault's unlock, lookup and saving, and
//! the address bar's list; for iOS also Shield as content rule lists and persona data store ids.
//! The engine (GeckoView, D151; WKWebView, D153) stays in the app; this crate never names it.
//!
//! The Kotlin and Swift bindings are generated from the built library (`src/bin/uniffi-bindgen.rs`).
//! The only `unsafe` is what UniFFI's macros emit; this crate's own code has none (rule 3).
//!
//! ponytail: the first surface only. Cosmetic filtering, scriptlets and persona identity scripts
//! join as the Android app reaches them.

#![deny(unsafe_code)]

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

uniffi::setup_scaffolding!();

/// The pack key, the same one the desktop app checks packs against (D39).
const PACK_KEY: &str = include_str!("../../../packaging/signing/pack-signing.pub.pem");

/// Every failure, as the Kotlin side sees it: one exception class with a variant per cause it may
/// act on, and a message.
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum RenegadeError {
    /// The input (a pack, a list index, an id) was refused.
    #[error("{0}")]
    Invalid(String),
    #[error("wrong master password")]
    WrongPassword,
    #[error("the vault is locked")]
    Locked,
    /// The app's [`Keystore`] (Android's keystore, iOS's Keychain) failed.
    #[error("keystore: {0}")]
    Keystore(String),
    /// Anything else: a file, the database.
    #[error("{0}")]
    Failed(String),
}

impl From<uniffi::UnexpectedUniFFICallbackError> for RenegadeError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Keystore(e.reason)
    }
}

fn failed(e: impl std::fmt::Display) -> RenegadeError {
    RenegadeError::Failed(e.to_string())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

// --- Shield ------------------------------------------------------------------------------------

/// What a request loads, as the engine says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ResourceKind {
    MainFrame,
    SubFrame,
    Stylesheet,
    Script,
    Image,
    Font,
    Media,
    Xhr,
    Ping,
    Object,
    Other,
}

impl From<ResourceKind> for renegade_engine::ResourceKind {
    fn from(kind: ResourceKind) -> Self {
        use renegade_engine::ResourceKind as K;
        match kind {
            ResourceKind::MainFrame => K::MainFrame,
            ResourceKind::SubFrame => K::SubFrame,
            ResourceKind::Stylesheet => K::Stylesheet,
            ResourceKind::Script => K::Script,
            ResourceKind::Image => K::Image,
            ResourceKind::Font => K::Font,
            ResourceKind::Media => K::Media,
            ResourceKind::Xhr => K::Xhr,
            ResourceKind::Ping => K::Ping,
            ResourceKind::Object => K::Object,
            ResourceKind::Other => K::Other,
        }
    }
}

/// A request a tab is about to send.
#[derive(Clone, Debug, uniffi::Record)]
pub struct ShieldRequest {
    pub url: String,
    /// `GET`, `POST`…
    pub method: String,
    /// The origin or URL of the frame that asks; empty if unknown.
    pub source: String,
    /// The tab's page (its main frame's URL); empty without a tab.
    pub page: String,
    pub kind: ResourceKind,
}

/// Shield's answer to a [`ShieldRequest`].
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ShieldVerdict {
    Allow,
    /// Fails as if the host did not exist.
    Block,
    /// Answered with a harmless stand-in.
    StandIn {
        mime: String,
        body: Vec<u8>,
    },
    /// Sent with changes: another address, another referrer, `Sec-GPC: 1`, and whether cookies
    /// go with it.
    Rewrite {
        url: Option<String>,
        referrer: Option<String>,
        gpc: bool,
        cookies: bool,
    },
}

impl From<renegade_engine::Verdict> for ShieldVerdict {
    // ponytail: the desktop's body filter and measuring (`filter_body`, `measure`) are left out
    // until the Android app filters bodies (GeckoView's `filterResponseData`, D151).
    fn from(verdict: renegade_engine::Verdict) -> Self {
        use renegade_engine::Verdict as V;
        match verdict {
            V::Allow => Self::Allow,
            V::Block => Self::Block,
            V::Redirect(stand_in) => Self::StandIn {
                mime: stand_in.mime,
                body: stand_in.body.to_vec(),
            },
            V::Rewrite(r) => Self::Rewrite {
                url: r.url,
                referrer: r.referrer,
                gpc: r.gpc,
                cookies: r.cookies,
            },
        }
    }
}

/// Layer 1: the filter lists compiled, asked about every request. Safe to share between threads.
#[derive(uniffi::Object)]
pub struct Shield(renegade_shield::Shield);

#[uniffi::export]
impl Shield {
    /// Shield over the lists the `lists` pack's `index_json` turns on by default, from their
    /// files in `dir` (`<id>.txt`, as downloaded). The engine compiled last time is reused when
    /// the same lists are unchanged; otherwise they are compiled (a second or two) and cached.
    #[uniffi::constructor]
    pub fn from_lists(dir: String, index_json: String) -> Result<Arc<Self>, RenegadeError> {
        let lists: Vec<_> = renegade_shield::index(&index_json)
            .map_err(|e| RenegadeError::Invalid(e.to_string()))?
            .into_iter()
            .filter(|list| list.default)
            .collect();
        let store = renegade_shield::Lists::new(PathBuf::from(dir));
        let ids: Vec<String> = lists.iter().map(|list| list.id.clone()).collect();
        let engine = match store.cached(&ids) {
            (Some(engine), true) => engine,
            _ => store.compile(&lists),
        };
        Ok(Arc::new(Self(renegade_shield::Shield::new(engine, []))))
    }

    /// Shield over filter rules given as text (one list), for tests and a first run.
    #[uniffi::constructor]
    pub fn from_rules(rules: String) -> Arc<Self> {
        let mut set = adblock::lists::FilterSet::new(false);
        set.add_filter_list(rules, adblock::lists::ParseOptions::default());
        let engine = adblock::Engine::new_with_filter_set(set);
        Arc::new(Self(renegade_shield::Shield::new(engine, [])))
    }

    /// What to do with `request`. Microseconds; call it from the app's handler of the
    /// built-in extension's `webRequest` message (D151).
    pub fn check(&self, request: ShieldRequest) -> ShieldVerdict {
        let request = renegade_engine::Request {
            url: request.url,
            method: request.method,
            source: request.source,
            page: request.page,
            kind: request.kind.into(),
            ..Default::default()
        };
        self.0.check(&request).into()
    }

    /// The stand-ins `$redirect` rules name: the `shield-core` pack's `stand-ins.json`.
    pub fn set_stand_ins(&self, json: String) -> Result<(), RenegadeError> {
        let stand_ins =
            renegade_shield::stand_ins(&json).map_err(|e| RenegadeError::Invalid(e.to_string()))?;
        self.0.set_stand_ins(stand_ins);
        Ok(())
    }

    /// Pauses (or resumes) Shield on `site`, a registrable domain.
    pub fn set_paused(&self, site: String, paused: bool) {
        self.0.set_paused(&site, paused);
    }
}

/// The most rules WebKit compiles into one content rule list. Apple's documentation gives no
/// number; 150,000 is WebKit's limit since 2020 (WebKit bug 205719, S12).
const CONTENT_RULE_LIMIT: usize = 150_000;

/// Layer 1 and plain cosmetic hiding for iOS (D153): the lists the `lists` pack's `index_json`
/// turns on by default, from their files in `dir`, as WebKit content rule lists. Each is JSON
/// for `WKContentRuleListStore.compileContentRuleList`; add them all to every tab's
/// `WKUserContentController`. The `shield-core` pack's `wall_loaders` are left out, as on the
/// desktop. Call it after the lists download, not per start: WebKit keeps what it compiled.
#[uniffi::export]
pub fn content_rule_lists(
    dir: String,
    index_json: String,
    wall_loaders: String,
) -> Result<Vec<String>, RenegadeError> {
    let lists: Vec<_> = renegade_shield::index(&index_json)
        .map_err(|e| RenegadeError::Invalid(e.to_string()))?
        .into_iter()
        .filter(|list| list.default)
        .collect();
    renegade_shield::Lists::new(PathBuf::from(dir))
        .with_wall_loaders(&wall_loaders)
        .content_rules(&lists, CONTENT_RULE_LIMIT)
        .map_err(failed)
}

// --- Packs -------------------------------------------------------------------------------------

/// A file a pack's manifest lists.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PackFile {
    pub path: String,
    pub size: u64,
    /// `sha256:<64 hex digits>`.
    pub hash: String,
}

/// A pack's manifest, checked (see [`verify_pack`]).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PackManifest {
    pub name: String,
    pub version: u64,
    pub files: Vec<PackFile>,
}

impl From<renegade_updater::Manifest> for PackManifest {
    fn from(m: renegade_updater::Manifest) -> Self {
        Self {
            name: m.name,
            version: m.version,
            files: m
                .files
                .into_iter()
                .map(|f| PackFile {
                    path: f.path,
                    size: f.size,
                    hash: f.hash,
                })
                .collect(),
        }
    }
}

fn pack_error(e: renegade_updater::Error) -> RenegadeError {
    match e {
        renegade_updater::Error::Io(e) => failed(e),
        e => RenegadeError::Invalid(e.to_string()),
    }
}

/// The packs installed in the app's folder, checked against the pack key. The seed copies the app
/// carries are the app's: a pack with no version installed here has none to give.
#[derive(uniffi::Object)]
pub struct Packs {
    installed: renegade_updater::Installed,
    keys: Vec<[u8; 32]>,
    /// The app's version, `x.y.z`, against a manifest's `min_app`.
    app: String,
}

#[uniffi::export]
impl Packs {
    #[uniffi::constructor]
    pub fn open(dir: String, app_version: String) -> Result<Arc<Self>, RenegadeError> {
        let key = renegade_updater::public_key(PACK_KEY).map_err(pack_error)?;
        Ok(Arc::new(Self::with_keys(dir, vec![key], app_version)))
    }

    /// The manifest of pack `name`, if `signature` signs its exact bytes with the pack key and it
    /// says only what a manifest may. What to fetch next.
    pub fn verify(
        &self,
        name: String,
        manifest: Vec<u8>,
        signature: Vec<u8>,
    ) -> Result<PackManifest, RenegadeError> {
        renegade_updater::verify(&name, &manifest, &signature, &self.keys, &self.app)
            .map(Into::into)
            .map_err(pack_error)
    }

    /// Installs pack `name` from its signed manifest and its files (each checked against the
    /// manifest's size and hash), and makes it the version in use. Returns that version.
    pub fn install(
        &self,
        name: String,
        manifest: Vec<u8>,
        signature: Vec<u8>,
        files: HashMap<String, Vec<u8>>,
    ) -> Result<u64, RenegadeError> {
        let parsed = renegade_updater::verify(&name, &manifest, &signature, &self.keys, &self.app)
            .map_err(pack_error)?;
        let files = files.into_iter().collect();
        self.installed
            .install(&parsed, &manifest, &signature, &files)
            .map_err(pack_error)?;
        Ok(parsed.version)
    }

    /// The version of `name` in use, or `None` for the seed copy.
    pub fn version(&self, name: String) -> Option<u64> {
        self.installed.version(&name)
    }

    /// The files of the version of `name` in use, by path; `None` when the seed copy is in use.
    /// An error means that version is damaged: [`Packs::roll_back`] it.
    pub fn files(&self, name: String) -> Result<Option<HashMap<String, Vec<u8>>>, RenegadeError> {
        match self.installed.files(&name) {
            None => Ok(None),
            Some(files) => Ok(Some(files.map_err(pack_error)?.into_iter().collect())),
        }
    }

    /// Marks the version of `name` in use bad and goes back to the one before (or the seed copy).
    /// False if the seed copy was in use already.
    pub fn roll_back(&self, name: String) -> Result<bool, RenegadeError> {
        self.installed.roll_back(&name).map_err(pack_error)
    }
}

impl Packs {
    fn with_keys(dir: String, keys: Vec<[u8; 32]>, app: String) -> Self {
        Self {
            installed: renegade_updater::Installed::new(PathBuf::from(dir)),
            keys,
            app,
        }
    }
}

// --- Personas ----------------------------------------------------------------------------------

/// A persona as the app keeps it. The seed stays in the app's own storage: whoever holds it can
/// work out the persona's fingerprint answers (D41).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PersonaRecord {
    /// Also the name of its storage: see [`persona_storage_name`].
    pub id: String,
    pub label: String,
    /// `#rrggbb`.
    pub colour: String,
    pub glyph: String,
    pub character_json: String,
    pub seed: Vec<u8>,
    /// Its storage lives in memory and it is never kept.
    pub burner: bool,
}

/// The name of persona `id`'s storage: its GeckoView `contextId`, one cookie and storage jar per
/// persona (D151). Refused unless `id` is a persona id, which also keeps it a plain file name.
#[uniffi::export]
pub fn persona_storage_name(id: String) -> Result<String, RenegadeError> {
    match renegade_personas::valid_id(&id) {
        true => Ok(id),
        false => Err(RenegadeError::Invalid(format!(
            "`{id}` is not a persona id"
        ))),
    }
}

/// The identifier of persona `id`'s `WKWebsiteDataStore` on iOS (`forIdentifier:`, which takes a
/// UUID): the same id gives the same UUID, so nothing more is kept. A version 8 UUID (RFC 9562)
/// from the SHA-256 of the id. Refused unless `id` is a persona id.
#[uniffi::export]
pub fn persona_data_store_id(id: String) -> Result<String, RenegadeError> {
    let id = persona_storage_name(id)?;
    let hash = ring::digest::digest(
        &ring::digest::SHA256,
        format!("renegade persona {id}").as_bytes(),
    );
    let mut b = [0u8; 16];
    b.copy_from_slice(&hash.as_ref()[..16]);
    b[6] = (b[6] & 0x0f) | 0x80;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// A new persona with a fresh seed and the character it draws from the `identity` pack, called
/// `label` or by its character's name, with a colour and an id none of `others` has. The first
/// persona that is not a burner is `tabs`.
#[uniffi::export]
pub fn new_persona(
    identity_pack_json: String,
    label: Option<String>,
    burner: bool,
    others: Vec<PersonaRecord>,
) -> Result<PersonaRecord, RenegadeError> {
    let pack = renegade_personas::IdentityPack::from_json(&identity_pack_json)
        .map_err(|e| RenegadeError::Invalid(e.to_string()))?;
    let others = others
        .into_iter()
        .map(|record| {
            let burner = record.burner;
            let stored = renegade_store::StoredPersona {
                id: record.id,
                label: record.label,
                colour: record.colour,
                glyph: record.glyph,
                character_json: record.character_json,
                seed: record.seed,
                // ponytail: the Android app has no symbols yet; only ids and colours matter here.
                symbol: String::new(),
            };
            let mut persona = renegade_personas::Persona::from_stored(stored)
                .map_err(|e| RenegadeError::Invalid(e.to_string()))?;
            persona.burner = burner;
            Ok(persona)
        })
        .collect::<Result<Vec<_>, RenegadeError>>()?;
    let mut persona = renegade_personas::Persona::new(&pack, label.as_deref(), burner, &others)
        .map_err(failed)?;
    // `stored` gives nothing for a burner, which the desktop never keeps; the app keeps its
    // record in memory all the same.
    persona.burner = false;
    let stored = persona
        .stored()
        .ok_or_else(|| failed("a persona that is not a burner has a record"))?;
    Ok(PersonaRecord {
        id: stored.id,
        label: stored.label,
        colour: stored.colour,
        glyph: stored.glyph,
        character_json: stored.character_json,
        seed: stored.seed,
        burner,
    })
}

// --- Vault -------------------------------------------------------------------------------------

/// Where the secret that opens the vault is kept, implemented by the app: the Android keystore in
/// Kotlin, the Keychain in Swift (an item behind `SecAccessControl`, S12). Names are
/// `Renegade vault <id>`; secrets are 32 bytes.
#[uniffi::export(with_foreign)]
pub trait Keystore: Send + Sync {
    fn read(&self, name: String) -> Result<Option<Vec<u8>>, RenegadeError>;
    fn write(&self, name: String, secret: Vec<u8>) -> Result<(), RenegadeError>;
}

struct KeystoreAdapter(Arc<dyn Keystore>);

impl renegade_vault::Keystore for KeystoreAdapter {
    fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        let secret = self.0.read(name.to_owned()).map_err(|e| e.to_string())?;
        Ok(secret.map(Zeroizing::new))
    }
    fn write(&self, name: &str, secret: &[u8]) -> Result<(), String> {
        self.0
            .write(name.to_owned(), secret.to_vec())
            .map_err(|e| e.to_string())
    }
}

/// A saved login.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct VaultLogin {
    pub id: i64,
    /// The registrable domain it fills on.
    pub site: String,
    /// The exact origin it was saved on.
    pub origin: String,
    pub username: String,
    pub password: String,
    /// The persona it was used in, if any.
    pub persona: Option<String>,
}

impl std::fmt::Debug for VaultLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VaultLogin")
            .field("id", &self.id)
            .field("site", &self.site)
            .finish_non_exhaustive()
    }
}

fn vault_error(e: renegade_vault::Error) -> RenegadeError {
    use renegade_vault::Error as E;
    match e {
        E::WrongPassword => RenegadeError::WrongPassword,
        E::Locked => RenegadeError::Locked,
        E::Keystore(why) => RenegadeError::Keystore(why),
        e => failed(e),
    }
}

/// The password vault (docs/specs/vault.md). Without a master password it is open; with one it
/// stays locked until [`Vault::unlock`], and locks itself after 15 minutes unused.
#[derive(uniffi::Object)]
pub struct Vault(Mutex<renegade_vault::Vault>);

#[uniffi::export]
impl Vault {
    /// Opens (or creates) the vault at `path`, its secret in `keystore`.
    #[uniffi::constructor]
    pub fn open(path: String, keystore: Arc<dyn Keystore>) -> Result<Arc<Self>, RenegadeError> {
        let vault = renegade_vault::Vault::open(path.as_ref(), &KeystoreAdapter(keystore))
            .map_err(vault_error)?;
        Ok(Arc::new(Self(Mutex::new(vault))))
    }

    pub fn has_master_password(&self) -> bool {
        lock(&self.0).has_master_password()
    }

    pub fn is_locked(&self) -> bool {
        lock(&self.0).is_locked()
    }

    pub fn unlock(&self, password: String) -> Result<(), RenegadeError> {
        let password = Zeroizing::new(password);
        lock(&self.0).unlock(&password).map_err(vault_error)
    }

    pub fn lock(&self) {
        lock(&self.0).lock();
    }

    /// The logins saved for `site`, a registrable domain.
    pub fn logins_for(&self, site: String) -> Result<Vec<VaultLogin>, RenegadeError> {
        let items = lock(&self.0).logins_for(&site).map_err(vault_error)?;
        Ok(items
            .into_iter()
            .map(|item| VaultLogin {
                id: item.id,
                site: item.login.site.clone(),
                origin: item.login.origin.clone(),
                username: item.login.username.clone(),
                password: item.login.password.clone(),
                persona: item.login.persona.clone(),
            })
            .collect())
    }
}

/// What to offer after a sign-in with a username and password on a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum VaultOffer {
    /// No login with that username: save it.
    Save,
    /// The login `id` has another password: update it.
    Update { id: i64 },
    /// The vault has it already.
    Known { id: i64 },
}

fn login(login: VaultLogin) -> renegade_vault::Login {
    renegade_vault::Login {
        site: login.site.clone(),
        origin: login.origin.clone(),
        username: login.username.clone(),
        password: login.password.clone(),
        persona: login.persona.clone(),
        notes: String::new(),
    }
}

#[uniffi::export]
impl Vault {
    /// What to offer after a sign-in on `site` as `username` with `password`.
    pub fn offer(
        &self,
        site: String,
        username: String,
        password: String,
    ) -> Result<VaultOffer, RenegadeError> {
        let password = Zeroizing::new(password);
        let offer = lock(&self.0)
            .offer(&site, &username, &password)
            .map_err(vault_error)?;
        Ok(match offer {
            renegade_vault::Offer::Save => VaultOffer::Save,
            renegade_vault::Offer::Update(id) => VaultOffer::Update { id },
            renegade_vault::Offer::Known(id) => VaultOffer::Known { id },
        })
    }

    /// Saves `login` (its `id` is ignored) as a new login, or over login `replace`; returns its id.
    pub fn save(&self, login: VaultLogin, replace: Option<i64>) -> Result<i64, RenegadeError> {
        let login = self::login(login);
        let mut vault = lock(&self.0);
        match replace {
            Some(id) => vault.update(id, &login).map(|()| id),
            None => vault.add(&login),
        }
        .map_err(vault_error)
    }

    /// Notes that login `id` was filled.
    pub fn mark_used(&self, id: i64) -> Result<(), RenegadeError> {
        lock(&self.0).mark_used(id).map_err(vault_error)
    }
}

/// The site of an `http` or `https` address, its registrable domain, as the vault and Shield key
/// sites: `news.example.co.uk` → `example.co.uk`.
#[uniffi::export]
pub fn site_of(url: String) -> Option<String> {
    renegade_shield::site(&url)
}

/// What a message of the vault's page agent says, checked and bounded (rule 9).
#[derive(Clone, PartialEq, uniffi::Enum)]
pub enum VaultHeard {
    /// A filled-in password was sent with its form.
    Submitted {
        username: String,
        password: String,
    },
    /// Whether the frame still shows a password field.
    Settled {
        password: bool,
    },
    /// A login field of the top frame has the keyboard; `new` on a sign-up or change form, or
    /// with `contact` a contact field.
    Focus {
        new: bool,
        contact: bool,
    },
    Blur,
}

impl std::fmt::Debug for VaultHeard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Submitted { .. } => f.write_str("Submitted { .. }"),
            Self::Settled { password } => write!(f, "Settled {{ password: {password} }}"),
            Self::Focus { new, contact } => write!(f, "Focus {{ new: {new}, contact: {contact} }}"),
            Self::Blur => f.write_str("Blur"),
        }
    }
}

/// The vault's reading of an agent message (page content): `None` unless it is one it takes.
#[uniffi::export]
pub fn hear_vault(message: String) -> Option<VaultHeard> {
    use renegade_vault::agent::Heard;
    Some(match renegade_vault::agent::hear(&message)? {
        Heard::Submitted { username, password } => VaultHeard::Submitted {
            username: username.to_string(),
            password: password.to_string(),
        },
        Heard::Settled { password } => VaultHeard::Settled { password },
        Heard::Focus { new, contact, .. } => VaultHeard::Focus { new, contact },
        Heard::Blur => VaultHeard::Blur,
    })
}

// --- Address bar -------------------------------------------------------------------------------

/// How a visit began, which sets its weight in the habit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum VisitKind {
    /// Picked from the address bar, typed, or opened from a bookmark.
    Chosen,
    /// Followed a link, or back and forward.
    Link,
    /// A tab that came back at start.
    Restored,
    Reload,
}

impl From<VisitKind> for renegade_nav::Kind {
    fn from(kind: VisitKind) -> Self {
        match kind {
            VisitKind::Chosen => Self::Chosen,
            VisitKind::Link => Self::Link,
            VisitKind::Restored => Self::Restored,
            VisitKind::Reload => Self::Reload,
        }
    }
}

/// A row of the address bar's list.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Suggestion {
    /// Where picking it goes.
    pub url: String,
    pub title: String,
    /// Set when the destination is a habit in several personas: this row opens in that one.
    pub persona: Option<String>,
}

/// The address bar's list for an input.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Suggestions {
    pub rows: Vec<Suggestion>,
    /// What the address bar may add after the input (inline completion).
    pub inline: Option<String>,
}

/// History and habit (docs/specs/tabs-and-omnibox.md): the address bar's ranking, kept in the
/// app's database.
#[derive(uniffi::Object)]
pub struct AddressBar(Mutex<(renegade_nav::History, renegade_store::Store)>);

#[uniffi::export]
impl AddressBar {
    /// History from the database at `path` (created if missing), grouped into destinations as the
    /// `destinations` pack's `destinations_json` says.
    #[uniffi::constructor]
    pub fn open(path: String, destinations_json: String) -> Result<Arc<Self>, RenegadeError> {
        let patterns = renegade_nav::Patterns::from_pack(&destinations_json)
            .map_err(|e| RenegadeError::Invalid(e.to_string()))?;
        let store = renegade_store::Store::open(path.as_ref()).map_err(failed)?;
        let history = renegade_nav::History::open(store.history().map_err(failed)?, patterns);
        Ok(Arc::new(Self(Mutex::new((history, store)))))
    }

    /// Tab `tab` (the app's id for it) went to `url` in persona `persona`, shown or not.
    pub fn navigated(&self, tab: u64, url: String, persona: String, kind: VisitKind, shown: bool) {
        let kind = if shown {
            kind.into()
        } else {
            renegade_nav::Kind::Background
        };
        lock(&self.0)
            .0
            .navigated(tab, &url, &persona, None, kind, shown, now_ms());
    }

    /// Tab `tab`'s page has this title.
    pub fn titled(&self, tab: u64, title: String) {
        lock(&self.0).0.titled(tab, &title);
    }

    /// Tab `tab` was shown or hidden: time on screen weighs a visit.
    pub fn shown(&self, tab: u64, shown: bool) {
        lock(&self.0).0.shown(tab, shown, now_ms());
    }

    /// Tab `tab` was closed.
    pub fn closed(&self, tab: u64) {
        lock(&self.0).0.closed(tab, now_ms());
    }

    /// The list for `input`, `rows` long at most.
    pub fn suggest(&self, input: String, rows: u32) -> Suggestions {
        let list = lock(&self.0).0.list(&input, now_ms(), rows as usize);
        Suggestions {
            rows: list
                .items
                .into_iter()
                .map(|item| Suggestion {
                    url: item.url,
                    title: item.title,
                    persona: item.persona,
                })
                .collect(),
            inline: list.inline,
        }
    }

    /// Writes what changed since the last save to the database: call it when the app goes to the
    /// background, and now and then.
    pub fn save(&self) -> Result<(), RenegadeError> {
        let mut guard = lock(&self.0);
        let (history, store) = &mut *guard;
        let writes = history.take_writes();
        store.save_history(&writes).map_err(failed)
    }
}

#[cfg(test)]
mod tests;
