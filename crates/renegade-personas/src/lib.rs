//! Personas (docs/specs/personas.md): a sealed jar of cookies and storage, and the made-up person
//! and device that sites are told about when they ask (D6). This crate holds the persona record,
//! its seed and what is derived from it (D13), and the character it draws from the `identity`
//! pack. The engine keeps each persona's jar in `engine/<id>/` (S3); `renegade-store` keeps the
//! records.
#![forbid(unsafe_code)]

use renegade_store::StoredPersona;
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("identity pack: {0}")]
    Pack(String),
    #[error("a stored persona is damaged: {0}")]
    Stored(String),
    #[error("the system's random generator failed")]
    Random,
}

pub type Result<T> = std::result::Result<T, Error>;

/// The id of the first persona made. Its jar is `engine/tabs/`, the directory every tab shared
/// before there were personas (M1, M2), so the logins made then carry over.
pub const FIRST: &str = "tabs";

/// The colours of personas' tab stripes and chips, for the shell's dark background. A new
/// persona takes the first one no other persona has.
pub const COLOURS: [&str; 8] = [
    "#4c9aff", "#e5534b", "#57ab5a", "#c69026", "#a371f7", "#39c5cf", "#db61a2", "#e0823d",
];

/// The secret every fingerprint answer of a persona is derived from (D13). It never leaves the
/// browser process: pages get only values derived from it, which reveal nothing about it.
#[derive(Clone, PartialEq, Eq)]
pub struct Seed([u8; 32]);

impl Seed {
    /// A fresh seed from the system's random generator.
    pub fn random() -> Result<Self> {
        let mut bytes = [0; 32];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| Error::Random)?;
        Ok(Self(bytes))
    }

    /// HMAC-SHA256 of `purpose` under the seed: the same for one persona and one purpose every
    /// time, unrelated across purposes and across personas.
    pub fn derive(&self, purpose: &str) -> [u8; 32] {
        let key = hmac::Key::new(hmac::HMAC_SHA256, &self.0);
        let mut out = [0; 32];
        out.copy_from_slice(hmac::sign(&key, purpose.as_bytes()).as_ref());
        out
    }
}

// The seed stays out of logs and panic messages.
impl std::fmt::Debug for Seed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Seed(…)")
    }
}

/// Who a persona claims to be, to whoever reads it: a character of a book, film or game, and a
/// fictional home.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Character {
    pub name: String,
    /// The work it comes from.
    pub from: String,
    pub home: Place,
}

/// A fictional place, and what the web APIs need of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Place {
    pub name: String,
    pub from: String,
    /// The real place that stands in for it: a filming location, or where the story is set.
    pub stand_in: String,
    /// The stand-in's coordinates, which the geolocation API answers.
    pub latitude: f64,
    pub longitude: f64,
    /// The stand-in's IANA time zone, for strict mode.
    pub time_zone: String,
}

#[derive(Debug, Deserialize)]
struct Name {
    name: String,
    from: String,
}

/// The `identity` pack's pools (`packs/identity/characters.json`).
#[derive(Debug)]
pub struct IdentityPack {
    names: Vec<Name>,
    places: Vec<Place>,
}

impl IdentityPack {
    /// Reads `characters.json`. Fields this version does not know are left for later ones.
    pub fn from_json(text: &str) -> Result<Self> {
        #[derive(Deserialize)]
        struct Pools {
            names: Vec<Name>,
            places: Vec<Place>,
        }
        let pools: Pools = serde_json::from_str(text).map_err(|e| Error::Pack(e.to_string()))?;
        if pools.names.is_empty() || pools.places.is_empty() {
            return Err(Error::Pack(
                "the name and place pools must not be empty".into(),
            ));
        }
        for name in &pools.names {
            check_text(&name.name)
                .and_then(|()| check_text(&name.from))
                .map_err(|e| Error::Pack(format!("name {:?}: {e}", name.name)))?;
        }
        for place in &pools.places {
            check_place(place).map_err(|e| Error::Pack(format!("place {:?}: {e}", place.name)))?;
        }
        Ok(Self {
            names: pools.names,
            places: pools.places,
        })
    }

    /// The character a persona with `seed` draws: a name and a place, each chosen by the seed.
    pub fn draw(&self, seed: &Seed) -> Character {
        let bytes = seed.derive("character");
        let pick = |at: usize, len: usize| {
            let mut word = [0; 8];
            word.copy_from_slice(&bytes[at..at + 8]);
            (u64::from_le_bytes(word) % len as u64) as usize
        };
        let name = &self.names[pick(0, self.names.len())];
        Character {
            name: name.name.clone(),
            from: name.from.clone(),
            home: self.places[pick(8, self.places.len())].clone(),
        }
    }

    /// A character drawn at random rather than from a seed: what **Regenerate** in Settings ›
    /// Personas offers (D158).
    pub fn draw_random(&self) -> Result<Character> {
        Ok(self.draw(&Seed::random()?))
    }
}

/// Checks a character the user edited in Settings › Personas (D158), at the trust boundary:
/// every text 1 to 100 printable characters, coordinates on Earth, an IANA zone name, and a
/// zone that fits the coordinates (the spec: the zone is the stand-in's). The message names the
/// field, for the user.
pub fn check_character(character: &Character) -> std::result::Result<(), String> {
    let home = &character.home;
    for (field, text) in [
        ("name", &character.name),
        ("work the name is from", &character.from),
        ("home", &home.name),
        ("work the home is from", &home.from),
        ("stand-in", &home.stand_in),
    ] {
        check_text(text)
            .map_err(|_| format!("The {field} must be 1 to 100 printable characters."))?;
    }
    check_place(home).map_err(|e| format!("The home: {e}."))?;
    if !zone_fits(&home.time_zone, home.latitude, home.longitude) {
        return Err(format!(
            "The time zone {} is not where the coordinates are.",
            home.time_zone
        ));
    }
    Ok(())
}

/// Whether `symbol` is one emoji or symbol, as a persona's mark before its tabs (D158): one
/// user-perceived character, so a tab cannot be given a word, a bidi override or nothing at all;
/// no letter or digit, which the tab's own icon already shows. ponytail: counted by hand rather
/// than by a grapheme segmenter: one base character, plus what joins to it (variation selectors,
/// skin tones, combining marks, keycaps, tags; each zero-width joiner joins one more), or a
/// flag's two regional indicators. A segmenter crate is the upgrade if a real symbol is refused.
pub fn valid_symbol(symbol: &str) -> bool {
    let joins = |c: char| {
        matches!(c as u32,
            0xFE00..=0xFE0F | 0x1F3FB..=0x1F3FF | 0x0300..=0x036F | 0x20D0..=0x20FF | 0xE0020..=0xE007F)
    };
    let regional = |c: char| (0x1F1E6..=0x1F1FF).contains(&(c as u32));
    let (mut bases, mut zwj, mut flags) = (0, 0, 0);
    for c in symbol.chars() {
        match c {
            '\u{200D}' => zwj += 1,
            c if joins(c) => {}
            c if regional(c) => flags += 1,
            c if c.is_control() || c.is_whitespace() || c.is_alphanumeric() || is_format(c) => {
                return false;
            }
            _ => bases += 1,
        }
    }
    let one = match flags {
        0 => bases == zwj + 1,
        2 => bases == 0 && zwj == 0,
        _ => false,
    };
    one && symbol.chars().count() <= 16
}

/// A Unicode format character (category Cf: bidi overrides, zero-width marks, tags), which the
/// standard library does not classify. Unicode 16's list.
pub fn is_format(c: char) -> bool {
    matches!(c as u32,
        0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x890..=0x891 | 0x8E2 | 0x180E
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F | 0xFEFF
        | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3
        | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}

/// Whether an IANA zone's area (`Europe/…`, `America/…`) holds the coordinates, by a generous
/// box per area. ponytail: boxes, not the zone's borders, so a zone of the right area but the
/// wrong country passes; the zone only matters for strict mode, which is not built. The upgrade
/// is a time zone database lookup by coordinates.
fn zone_fits(zone: &str, latitude: f64, longitude: f64) -> bool {
    let within = |(south, north): (f64, f64), (west, east): (f64, f64)| {
        (south..=north).contains(&latitude) && (west..=east).contains(&longitude)
    };
    match zone.split('/').next().unwrap_or_default() {
        "Europe" => within((27.0, 82.0), (-32.0, 70.0)),
        "Africa" => within((-36.0, 38.0), (-26.0, 64.0)),
        "America" => within((-56.0, 84.0), (-180.0, -15.0)),
        "Asia" => within((-11.0, 82.0), (25.0, 180.0)) || within((60.0, 72.0), (-180.0, -168.0)),
        "Australia" => within((-45.0, -9.0), (112.0, 160.0)),
        "Pacific" => {
            within((-60.0, 60.0), (110.0, 180.0)) || within((-60.0, 60.0), (-180.0, -75.0))
        }
        "Atlantic" => within((-60.0, 72.0), (-80.0, 20.0)),
        "Indian" => within((-55.0, 25.0), (30.0, 110.0)),
        "Antarctica" => latitude <= -60.0,
        "Arctic" => latitude >= 60.0,
        "Etc" => true,
        _ => false,
    }
}

/// The `identity` pack's device buckets (`devices.json`): what plausible answers are made of.
#[derive(Debug, Default, Deserialize)]
pub struct Devices {
    cores: Vec<u32>,
    #[serde(default)]
    gpus: Vec<Gpu>,
}

/// A graphics card a site may be told of: its WebGL names, and WebGPU's generic ones.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Gpu {
    /// `UNMASKED_VENDOR_WEBGL`.
    pub vendor: String,
    /// `UNMASKED_RENDERER_WEBGL`.
    pub renderer: String,
    /// `GPUAdapterInfo.vendor`.
    pub webgpu_vendor: String,
    /// `GPUAdapterInfo.architecture`.
    pub architecture: String,
}

impl Devices {
    /// Reads `devices.json`.
    pub fn from_json(text: &str) -> Result<Self> {
        let devices: Devices =
            serde_json::from_str(text).map_err(|e| Error::Pack(e.to_string()))?;
        if devices.cores.contains(&0) {
            return Err(Error::Pack("a core count of 0".into()));
        }
        let empty = |g: &Gpu| {
            [&g.vendor, &g.renderer, &g.webgpu_vendor, &g.architecture]
                .iter()
                .any(|s| s.trim().is_empty())
        };
        if devices.gpus.iter().any(empty) {
            return Err(Error::Pack("a graphics card with an empty name".into()));
        }
        Ok(devices)
    }

    /// The core count a site is told (`navigator.hardwareConcurrency`), from its site key: one
    /// of the two smallest buckets not below the machine's `real` count, so that no page gets
    /// fewer threads than it could use (rule 8); the real count where no bucket is that big.
    pub fn cores(&self, site_key: &[u8; 32], real: u32) -> u32 {
        let mut fit: Vec<u32> = self.cores.iter().copied().filter(|&c| c >= real).collect();
        fit.sort_unstable();
        fit.truncate(2);
        match fit.len() {
            0 => real,
            n => fit[(site_key[0] as usize) % n],
        }
    }
}

/// Where sites' pages say who is signed in: the `identity` pack's `accounts.json`
/// (docs/specs/personas.md, "Knowing the account name"). Read locally, kept locally.
#[derive(Debug, Default)]
pub struct AccountHints(Vec<(String, regex::Regex)>);

/// The longest account name kept.
const ACCOUNT_MAX: usize = 64;

impl AccountHints {
    /// Reads `accounts.json`: for each site (a registrable domain), a pattern with exactly one
    /// group, which captures the account name in the page's HTML.
    pub fn from_json(text: &str) -> Result<Self> {
        #[derive(Deserialize)]
        struct Hint {
            site: String,
            pattern: String,
        }
        #[derive(Deserialize)]
        struct Hints {
            accounts: Vec<Hint>,
        }
        let hints: Hints = serde_json::from_str(text).map_err(|e| Error::Pack(e.to_string()))?;
        let mut all = Vec::new();
        for hint in hints.accounts {
            let bad = |what: &str| Error::Pack(format!("account hint for {:?}: {what}", hint.site));
            check_text(&hint.site).map_err(|e| bad(&e))?;
            let pattern = regex::Regex::new(&hint.pattern).map_err(|e| bad(&e.to_string()))?;
            if pattern.captures_len() != 2 {
                return Err(bad("the pattern must have exactly one group"));
            }
            all.push((hint.site, pattern));
        }
        Ok(Self(all))
    }

    /// Whether the pack says where `site`'s pages name the signed-in account.
    pub fn knows(&self, site: &str) -> bool {
        self.0.iter().any(|(s, _)| s == site)
    }

    /// The account signed in on a page of `site`, read from its HTML: printable, at most 64
    /// characters, the HTML's entities for `&`, `<`, `>` and quotes decoded. A page that names
    /// none (signed out, or a page without it) gives `None`.
    pub fn read(&self, site: &str, html: &str) -> Option<String> {
        let (_, pattern) = self.0.iter().find(|(s, _)| s == site)?;
        let raw = pattern.captures(html)?.get(1)?.as_str();
        let name = raw
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&");
        let name = name.trim();
        (!name.is_empty()
            && name.chars().count() <= ACCOUNT_MAX
            && !name.chars().any(char::is_control))
        .then(|| name.to_owned())
    }
}

/// A persona: one jar of cookies and storage, and one made-up identity.
#[derive(Clone, Debug, PartialEq)]
pub struct Persona {
    /// Also the name of its jar, `engine/<id>/` (see [`valid_id`]).
    pub id: String,
    /// What the user calls it ("Work"). The character's name until the user renames it.
    pub label: String,
    /// `#rrggbb`.
    pub colour: String,
    pub glyph: String,
    pub character: Character,
    pub seed: Seed,
    /// The emoji or symbol before its tabs, the user's pick ([`valid_symbol`]); empty for none.
    /// A burner has none: the shell shows ⚡ for every burner.
    pub symbol: String,
    /// A burner: its jar lives in memory, it goes with its last tab, and it is never stored.
    pub burner: bool,
}

impl Persona {
    /// A new persona, with a fresh seed and the character it draws; called `label`, or by its
    /// character's name; with the first colour none of `others` has, and an id none of them has.
    /// The first persona that is not a burner gets [`FIRST`].
    pub fn new(
        pack: &IdentityPack,
        label: Option<&str>,
        burner: bool,
        others: &[Persona],
    ) -> Result<Self> {
        let seed = Seed::random()?;
        let character = pack.draw(&seed);
        let label = label
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .unwrap_or(&character.name)
            .to_owned();
        let id = match others.iter().all(|p| p.burner) && !burner {
            true => FIRST.to_owned(),
            false => new_id(others)?,
        };
        let colour = COLOURS
            .iter()
            .find(|c| others.iter().all(|p| p.colour != **c))
            .unwrap_or(&COLOURS[others.len() % COLOURS.len()]);
        Ok(Self {
            id,
            glyph: label
                .chars()
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .collect(),
            label,
            colour: (*colour).to_owned(),
            character,
            seed,
            symbol: String::new(),
            burner,
        })
    }

    /// The key every per-site answer is derived from, `HMAC(seed, "identity")` (D41): what a
    /// renderer may be given, since it reveals nothing about the seed.
    pub fn identity_key(&self) -> [u8; 32] {
        self.seed.derive("identity")
    }

    /// What the persona's tabs carry to the engine and their renderers (D41): the identity key
    /// (never the seed) and the persona's constant answers, as JSON. [`SiteIdentity::new`]
    /// reads it.
    pub fn carried(&self) -> String {
        let home = &self.character.home;
        serde_json::json!({
            "key": key_to_hex(&self.identity_key()),
            "place": home.name,
            "latitude": home.latitude,
            "longitude": home.longitude,
        })
        .to_string()
    }

    /// The record the store keeps, or `None` for a burner, which never reaches the disk.
    // ponytail: the seed is stored as it is until the vault (M5) gives a key to encrypt it with
    // (docs/specs/personas.md, Data). It is no credential: what it unlocks is the fingerprint
    // answers, and whoever can read the database can read the persona's cookies beside it.
    pub fn stored(&self) -> Option<StoredPersona> {
        (!self.burner).then(|| StoredPersona {
            id: self.id.clone(),
            label: self.label.clone(),
            colour: self.colour.clone(),
            glyph: self.glyph.clone(),
            // A Character always serializes: strings and finite numbers.
            character_json: serde_json::to_string(&self.character).unwrap_or_default(),
            seed: self.seed.0.to_vec(),
            symbol: self.symbol.clone(),
        })
    }

    /// A persona the store kept, checked again: its id becomes a directory and its colour goes
    /// into the shell, so an edited or damaged database must not reach anywhere else.
    pub fn from_stored(stored: StoredPersona) -> Result<Self> {
        let damaged = |what: &str| Error::Stored(format!("{}: {what}", stored.id));
        if !valid_id(&stored.id) {
            return Err(damaged("not a persona id"));
        }
        let seed = <[u8; 32]>::try_from(stored.seed.as_slice())
            .map_err(|_| damaged("its seed is not 32 bytes"))?;
        let character: Character = serde_json::from_str(&stored.character_json)
            .map_err(|e| damaged(&format!("its character: {e}")))?;
        check_text(&character.name)
            .and_then(|()| check_text(&character.from))
            .and_then(|()| check_place(&character.home))
            .map_err(|e| damaged(&format!("its character: {e}")))?;
        if !valid_colour(&stored.colour) {
            return Err(damaged("its colour is not #rrggbb"));
        }
        Ok(Self {
            id: stored.id,
            label: stored.label,
            colour: stored.colour,
            glyph: stored.glyph,
            character,
            seed: Seed(seed),
            // A damaged symbol is dropped, not the persona: it is only decoration.
            symbol: Some(stored.symbol)
                .filter(|s| valid_symbol(s))
                .unwrap_or_default(),
            burner: false,
        })
    }
}

/// The key of one site's answers, `HMAC(identity key, site)` (D13, D41): the same wherever it
/// is worked out, in the browser process or in a renderer that was given the identity key.
/// `site` is the top-level page's registrable domain.
pub fn site_key(identity_key: &[u8; 32], site: &str) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, identity_key);
    let mut out = [0; 32];
    out.copy_from_slice(hmac::sign(&key, site.as_bytes()).as_ref());
    out
}

/// One persona's answers to one top-level site (D13, D41), worked out wherever the tab's
/// [`Persona::carried`] is known: the engine, a renderer, a body filter.
#[derive(Clone, Debug, PartialEq)]
pub struct SiteIdentity {
    key: [u8; 32],
    place: String,
    location: (f64, f64),
}

#[derive(Deserialize)]
struct Carried {
    key: String,
    place: String,
    latitude: f64,
    longitude: f64,
}

/// The identity script (layer 2, D46): an expression, a function of the values.
const SCRIPT: &str = include_str!("identity.js");

impl SiteIdentity {
    /// The answers to `site` (a registrable domain) of the persona whose tab carries `carried`;
    /// `None` for a tab that carries none, or something else.
    pub fn new(carried: &str, site: &str) -> Option<Self> {
        let carried: Carried = serde_json::from_str(carried).ok()?;
        let key = key_from_hex(&carried.key)?;
        Some(Self {
            key: site_key(&key, site),
            place: carried.place,
            location: (carried.latitude, carried.longitude),
        })
    }

    /// Where the geolocation API says the persona is: its home's real-world stand-in, the same
    /// for every site (fiction, not a device answer).
    pub fn location(&self) -> (f64, f64) {
        self.location
    }

    /// The core count told (see [`Devices::cores`]), on a machine with `real` cores.
    pub fn cores(&self, devices: &Devices, real: u32) -> u32 {
        devices.cores(&self.key, real)
    }

    /// What names this persona and site in the list of truth-mode sites every renderer is given
    /// (D47): it tells neither which persona nor which site, and nothing it can be undone into.
    pub fn truth_tag(&self) -> String {
        key_to_hex(&site_key(&self.key, "truth"))[..32].to_owned()
    }

    /// The graphics card told, if the pack names any.
    pub fn gpu<'a>(&self, devices: &'a Devices) -> Option<&'a Gpu> {
        match devices.gpus.len() {
            0 => None,
            n => devices.gpus.get(self.key[1] as usize % n),
        }
    }

    /// The identity script with this site's values, to run before anything else in a frame or a
    /// worker (docs/specs/personas.md, "How it is implemented"). Plain ASCII, so it can go in
    /// front of a script in any encoding.
    pub fn script(&self, devices: &Devices, real: u32) -> String {
        let values = serde_json::json!({
            "noise": u32::from_le_bytes([self.key[4], self.key[5], self.key[6], self.key[7]]),
            "gpu": self.gpu(devices),
            "place": self.place,
            "cores": self.cores(devices, real),
        });
        format!("({SCRIPT})({});\n", ascii(&values.to_string()))
    }
}

/// `json` with every character past ASCII written as a `\u` escape, which JSON and JavaScript
/// both read back as it was.
fn ascii(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        match c.is_ascii() {
            true => out.push(c),
            false => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out
}

/// A shared worker's script with `script` in front (D41: its body is the only way in), after a
/// byte order mark and a `"use strict"` directive if it starts with them, so that the worker
/// stays as strict as it was.
pub fn prepend(script: &str, body: &[u8]) -> Vec<u8> {
    let bom = match body.starts_with(b"\xef\xbb\xbf") {
        true => 3,
        false => 0,
    };
    let start = body[bom..]
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map_or(body.len(), |i| bom + i);
    let rest = &body[start..];
    let directive = [&b"'use strict'"[..], &b"\"use strict\""[..]]
        .iter()
        .find(|d| rest.starts_with(d))
        .map_or(0, |d| {
            d.len() + usize::from(rest.get(d.len()) == Some(&b';'))
        });
    let at = match directive {
        0 => bom,
        n => start + n,
    };
    let mut out = Vec::with_capacity(body.len() + script.len() + 1);
    out.extend_from_slice(&body[..at]);
    if directive > 0 {
        out.push(b'\n');
    }
    out.extend_from_slice(script.as_bytes());
    out.extend_from_slice(&body[at..]);
    out
}

/// A key as hex, as it travels to the engine.
fn key_to_hex(key: &[u8; 32]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

/// A key from its hex, or `None` if it is not 64 hex digits.
fn key_from_hex(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut key = [0; 32];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(key)
}

/// Whether `id` can name a persona's jar: 1 to 32 lowercase ASCII letters, digits and dashes, so
/// that it stays one directory inside the engine's root (S3, rule 1); never `default`, Chromium's
/// own profile there in any letter case (S3), nor a name Windows keeps for a device.
pub fn valid_id(id: &str) -> bool {
    let device = matches!(id, "con" | "prn" | "aux" | "nul")
        || (id.len() == 4
            && (id.starts_with("com") || id.starts_with("lpt"))
            && id.as_bytes()[3].is_ascii_digit());
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && id != "default"
        && !device
}

/// Eight random hex digits that no other persona has as its id.
fn new_id(others: &[Persona]) -> Result<String> {
    let random = SystemRandom::new();
    loop {
        let mut bytes = [0u8; 4];
        random.fill(&mut bytes).map_err(|_| Error::Random)?;
        let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        if others.iter().all(|p| p.id != id) {
            return Ok(id);
        }
    }
}

fn valid_colour(colour: &str) -> bool {
    colour.len() == 7
        && colour.starts_with('#')
        && colour[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// A name or a title: something, short, printable.
fn check_text(text: &str) -> std::result::Result<(), String> {
    if text.trim().is_empty() || text.chars().count() > 100 || text.chars().any(char::is_control) {
        return Err(format!("{text:?} is empty, too long or not printable"));
    }
    Ok(())
}

fn check_place(place: &Place) -> std::result::Result<(), String> {
    check_text(&place.name)?;
    check_text(&place.from)?;
    check_text(&place.stand_in)?;
    if !(-90.0..=90.0).contains(&place.latitude) || !(-180.0..=180.0).contains(&place.longitude) {
        return Err("its coordinates are not on Earth".into());
    }
    // An IANA zone name: `Area/Location`, as the engine's time zone override takes it.
    let zone = &place.time_zone;
    let zone_ok = zone.len() <= 64
        && zone.contains('/')
        && !zone.starts_with('/')
        && !zone.ends_with('/')
        && zone
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_+-".contains(&b));
    if !zone_ok {
        return Err(format!("{zone:?} is not a time zone name"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const PACK: &str = include_str!("../../../packs/identity/characters.json");

    fn pack() -> IdentityPack {
        IdentityPack::from_json(PACK).unwrap()
    }

    #[test]
    fn the_seed_pack_is_valid() {
        let pack = pack();
        assert!(pack.names.len() >= 40, "{}", pack.names.len());
        assert!(pack.places.len() >= 30, "{}", pack.places.len());
        let names: HashSet<_> = pack.names.iter().map(|n| &n.name).collect();
        assert_eq!(names.len(), pack.names.len(), "no name twice");
    }

    #[test]
    fn a_pack_with_bad_entries_is_refused() {
        let place = |latitude: &str, longitude: &str, zone: &str| {
            format!(
                r#"{{ "name": "Mordor", "from": "LotR", "standIn": "Tongariro", "latitude": {latitude}, "longitude": {longitude}, "timeZone": "{zone}" }}"#
            )
        };
        let good = place("-39.1", "175.6", "Pacific/Auckland");
        let name = r#"{ "name": "Bruce Wayne", "from": "Batman" }"#;
        let with = |names: &str, places: &str, more: &str| {
            IdentityPack::from_json(&format!(
                r#"{{ "names": [{names}], "places": [{places}]{more} }}"#
            ))
        };
        assert!(with(name, &good, "").is_ok());
        assert!(with("", &good, "").is_err(), "an empty pool");
        assert!(with(name, "", "").is_err(), "an empty pool");
        assert!(with(r#"{ "name": " ", "from": "Batman" }"#, &good, "").is_err());
        assert!(with(r#"{ "name": "Bruce", "from": "Batman" }"#, &good, "").is_err());
        for bad in [
            place("91", "175.6", "Pacific/Auckland"),
            place("-39.1", "-181", "Pacific/Auckland"),
            place("-39.1", "175.6", "Auckland"),
            place("-39.1", "175.6", "Pacific/Auckland; x"),
            place("-39.1", "175.6", "/etc/x"),
        ] {
            assert!(with(name, &bad, "").is_err(), "{bad}");
        }
        // Later versions of the pack may add pools; this one reads what it knows.
        assert!(with(name, &good, r#", "buckets": {}"#).is_ok());
    }

    #[test]
    fn a_site_is_told_the_same_core_count_every_time_never_fewer_than_the_machine_has() {
        let devices =
            Devices::from_json(include_str!("../../../packs/identity/devices.json")).unwrap();
        let pack = pack();
        let persona = Persona::new(&pack, None, false, &[]).unwrap();
        let key = persona.identity_key();
        let told = |site: &str, real| devices.cores(&site_key(&key, site), real);
        assert_eq!(told("example.com", 8), told("example.com", 8), "stable");
        for real in [2, 4, 6, 8, 16, 20, 24] {
            let seen: HashSet<u32> = (0..50)
                .map(|i| told(&format!("site{i}.example"), real))
                .collect();
            assert!(seen.iter().all(|&c| c >= real), "{real}: {seen:?}");
            assert_eq!(
                seen.len(),
                2,
                "two answers spread over sites, {real}: {seen:?}"
            );
        }
        assert_eq!(
            told("example.com", 64),
            64,
            "no bucket that big: the real count"
        );
        // Another persona, another key: its own answers.
        let other = Persona::new(&pack, None, false, std::slice::from_ref(&persona)).unwrap();
        assert_ne!(
            site_key(&key, "example.com"),
            site_key(&other.identity_key(), "example.com")
        );
        assert_ne!(
            key,
            persona.seed.derive("character"),
            "keys apart from other uses"
        );
        assert!(Devices::from_json(r#"{ "cores": [0, 4] }"#).is_err());
        assert_eq!(key_from_hex(&key_to_hex(&key)), Some(key));
        assert_eq!(key_from_hex("00"), None);
        assert_eq!(key_from_hex(&"zz".repeat(32)), None);
    }

    #[test]
    fn account_names_are_read_where_the_pack_says_and_nowhere_else() {
        let hints =
            AccountHints::from_json(include_str!("../../../packs/identity/accounts.json")).unwrap();
        assert!(hints.knows("github.com") && !hints.knows("example.com"));
        let page = |login: &str| {
            format!(r#"<html><head><meta name="user-login" content="{login}"></head></html>"#)
        };
        assert_eq!(
            hints.read("github.com", &page("octocat")).as_deref(),
            Some("octocat")
        );
        assert_eq!(
            hints.read("github.com", &page("a&amp;b")).as_deref(),
            Some("a&b")
        );
        assert_eq!(hints.read("github.com", &page("")), None, "signed out");
        assert_eq!(hints.read("github.com", &page(&"x".repeat(65))), None);
        assert_eq!(hints.read("example.com", &page("octocat")), None);

        let one = |pattern: &str| {
            AccountHints::from_json(
                &serde_json::json!({ "accounts": [{ "site": "a.example", "pattern": pattern }] })
                    .to_string(),
            )
        };
        assert!(one(r"user=(\w+)").is_ok());
        assert!(one(r"user=\w+").is_err(), "no group");
        assert!(one(r"(user)=(\w+)").is_err(), "two groups");
        assert!(one("user=(").is_err(), "not a pattern");
    }

    #[test]
    fn a_site_gets_its_own_script_values_from_what_the_tab_carries_and_never_the_seed() {
        let devices =
            Devices::from_json(include_str!("../../../packs/identity/devices.json")).unwrap();
        let pack = pack();
        let mut persona = Persona::new(&pack, None, false, &[]).unwrap();
        persona.character.home.name = "Minas Tirith, Gondor".into();
        let carried = persona.carried();
        assert!(
            !carried.contains(&key_to_hex(&persona.seed.0)),
            "never the seed"
        );
        let at = |site: &str| SiteIdentity::new(&carried, site).unwrap();
        assert_eq!(at("example.com"), at("example.com"), "stable");
        assert_ne!(at("example.com"), at("example.org"));
        let gpus: HashSet<_> = (0..40)
            .map(|i| at(&format!("site{i}.example")).gpu(&devices).cloned())
            .map(|g| g.unwrap().renderer)
            .collect();
        assert!(gpus.len() > 2, "graphics cards spread over sites: {gpus:?}");
        assert_eq!(at("x.example").gpu(&Devices::default()), None);

        let script = at("example.com").script(&devices, 8);
        assert!(script.is_ascii());
        assert!(script.starts_with("(// Identity layer 2") && script.ends_with("});\n"));
        assert!(script.contains(r#""place":"Minas Tirith, Gondor""#));
        assert!(script.contains(r#""cores":"#));
        assert!(!script.contains(&key_to_hex(&persona.identity_key())));
        let wide = r#"{"place":"Mos Éisley 🚀"}"#;
        let escaped = ascii(wide);
        assert!(escaped.is_ascii(), "{escaped}");
        let read = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        assert_eq!(read(&escaped), read(wide), "read back as it was");

        assert_eq!(SiteIdentity::new("", "example.com"), None);
        assert_eq!(SiteIdentity::new(r#"{"key":"00","place":""}"#, "a.b"), None);
        let bad_gpu = r#"{ "cores": [4], "gpus": [{ "vendor": "", "renderer": "r", "webgpuVendor": "v", "architecture": "a" }] }"#;
        assert!(Devices::from_json(bad_gpu).is_err());
    }

    #[test]
    fn a_persona_shows_a_site_the_same_device_after_a_restart_and_another_to_other_sites() {
        let devices =
            Devices::from_json(include_str!("../../../packs/identity/devices.json")).unwrap();
        let persona = Persona::new(&pack(), None, false, &[]).unwrap();
        let again = Persona::from_stored(persona.stored().unwrap()).unwrap();
        let script = |p: &Persona, site: &str| {
            SiteIdentity::new(&p.carried(), site)
                .unwrap()
                .script(&devices, 8)
        };
        assert_eq!(
            script(&persona, "example.com"),
            script(&again, "example.com")
        );
        assert_ne!(
            script(&persona, "example.com"),
            script(&persona, "example.org")
        );
        let other = Persona::new(&pack(), None, false, std::slice::from_ref(&persona)).unwrap();
        assert_ne!(
            script(&persona, "example.com"),
            script(&other, "example.com")
        );
        // The truth tag: the same after a restart, another for another site or persona.
        let tag =
            |p: &Persona, site: &str| SiteIdentity::new(&p.carried(), site).unwrap().truth_tag();
        assert_eq!(tag(&persona, "example.com"), tag(&again, "example.com"));
        assert_eq!(tag(&persona, "example.com").len(), 32);
        assert_ne!(tag(&persona, "example.com"), tag(&persona, "example.org"));
        assert_ne!(tag(&persona, "example.com"), tag(&other, "example.com"));
    }

    #[test]
    fn a_shared_workers_script_gets_the_identity_script_first_and_stays_as_strict_as_it_was() {
        let p = |body: &str| String::from_utf8(prepend("S;", body.as_bytes())).unwrap();
        assert_eq!(p("let a = 1;"), "S;let a = 1;");
        assert_eq!(p(""), "S;");
        assert_eq!(p("'use strict';\nlet a;"), "'use strict';\nS;\nlet a;");
        assert_eq!(
            p("  \"use strict\"\nlet a;"),
            "  \"use strict\"\nS;\nlet a;"
        );
        assert_eq!(
            p("\u{feff}'use strict'; a()"),
            "\u{feff}'use strict';\nS; a()"
        );
        assert_eq!(p("\u{feff}a()"), "\u{feff}S;a()");
        assert_eq!(p("'use strictly'"), "S;'use strictly'", "not the directive");
    }

    #[test]
    fn a_seed_derives_the_same_values_every_time_and_unrelated_ones_for_another_purpose() {
        let seed = Seed::random().unwrap();
        assert_eq!(seed.derive("example.com"), seed.derive("example.com"));
        assert_ne!(seed.derive("example.com"), seed.derive("example.org"));
        assert_ne!(
            seed.derive("example.com"),
            Seed::random().unwrap().derive("example.com")
        );
        assert_eq!(format!("{seed:?}"), "Seed(…)");
    }

    #[test]
    fn the_character_follows_the_seed() {
        let pack = pack();
        let seed = Seed::random().unwrap();
        assert_eq!(pack.draw(&seed), pack.draw(&seed));
        let drawn: HashSet<_> = (0..200)
            .map(|_| {
                let c = pack.draw(&Seed::random().unwrap());
                (c.name, c.home.name)
            })
            .collect();
        assert!(drawn.len() > 100, "{} characters in 200 draws", drawn.len());
    }

    #[test]
    fn new_personas_get_the_first_id_once_then_their_own_ids_and_colours() {
        let pack = pack();
        let burner = Persona::new(&pack, None, true, &[]).unwrap();
        assert_ne!(burner.id, FIRST, "a burner never takes the first jar");
        let mut all = vec![burner];
        let first = Persona::new(&pack, Some(" Work "), false, &all).unwrap();
        assert_eq!(first.id, FIRST);
        assert_eq!((first.label.as_str(), first.glyph.as_str()), ("Work", "W"));
        all.push(first);
        for _ in 0..10 {
            let next = Persona::new(&pack, None, false, &all).unwrap();
            assert!(valid_id(&next.id) && next.id.len() == 8, "{}", next.id);
            assert!(all.iter().all(|p| p.id != next.id));
            assert_eq!(next.label, next.character.name, "named after its character");
            assert!(valid_colour(&next.colour));
            all.push(next);
        }
        let colours: Vec<_> = all.iter().map(|p| p.colour.as_str()).collect();
        assert_eq!(
            &colours[..8],
            &COLOURS,
            "each colour once before any repeats"
        );
        assert_ne!(all[1].seed, all[2].seed);
    }

    #[test]
    fn ids_stay_one_ordinary_directory() {
        for good in [FIRST, "0a1b2c3d", "work-2"] {
            assert!(valid_id(good), "{good}");
        }
        for bad in [
            "",
            "default",
            "Default",
            "DEFAULT",
            "System Profile",
            "..",
            "../tabs",
            "a/b",
            "a\\b",
            "nul",
            "com1",
            "lpt9",
            &"a".repeat(33),
        ] {
            assert!(!valid_id(bad), "{bad}");
        }
        assert!(valid_id("compute"), "only the device names themselves");
    }

    #[test]
    fn a_stored_persona_comes_back_the_same_and_a_damaged_one_is_refused() {
        let pack = pack();
        let persona = Persona::new(&pack, Some("Work"), false, &[]).unwrap();
        let stored = persona.stored().unwrap();
        assert_eq!(Persona::from_stored(stored.clone()).unwrap(), persona);
        let burner = Persona::new(&pack, None, true, std::slice::from_ref(&persona)).unwrap();
        assert!(burner.stored().is_none(), "a burner is never stored");

        let damaged = |change: fn(&mut StoredPersona)| {
            let mut stored = stored.clone();
            change(&mut stored);
            Persona::from_stored(stored).is_err()
        };
        assert!(damaged(|s| s.id = "../escape".into()));
        assert!(damaged(|s| s.id = "Default".into()));
        assert!(damaged(|s| s.seed.truncate(16)));
        assert!(damaged(|s| s.colour = "red; background: url(x)".into()));
        assert!(damaged(|s| s.character_json = "{}".into()));
        let mut far = persona.clone();
        far.character.home.latitude = 1000.0;
        assert!(Persona::from_stored(far.stored().unwrap()).is_err());
    }

    #[test]
    fn an_edited_character_is_checked_field_by_field_and_its_zone_against_its_coordinates() {
        let pack = pack();
        // Every place the pack has passes: the boxes are not too tight.
        for place in &pack.places {
            assert!(
                zone_fits(&place.time_zone, place.latitude, place.longitude),
                "{}",
                place.name
            );
        }
        let good = pack.draw_random().unwrap();
        assert_eq!(check_character(&good), Ok(()));
        let edit = |change: &dyn Fn(&mut Character)| {
            let mut c = good.clone();
            change(&mut c);
            check_character(&c)
        };
        assert!(
            edit(&|c| c.name = "  ".into())
                .unwrap_err()
                .contains("name")
        );
        assert!(edit(&|c| c.name = "x".repeat(101)).is_err(), "too long");
        assert!(
            edit(&|c| c.home.name = "Mor
dor"
            .into())
            .unwrap_err()
            .contains("home")
        );
        assert!(
            edit(&|c| c.home.stand_in = String::new())
                .unwrap_err()
                .contains("stand-in")
        );
        assert!(edit(&|c| c.home.latitude = 91.0).is_err(), "off Earth");
        assert!(edit(&|c| c.home.time_zone = "Mars/Olympus Mons".into()).is_err());
        // Tongariro is in New Zealand: Pacific/Auckland fits, Europe/London does not.
        fn tongariro(c: &mut Character, zone: &str) {
            (c.home.latitude, c.home.longitude) = (-39.1, 175.6);
            c.home.time_zone = zone.into();
        }
        assert_eq!(edit(&|c| tongariro(c, "Pacific/Auckland")), Ok(()));
        assert!(
            edit(&|c| tongariro(c, "Europe/London"))
                .unwrap_err()
                .contains("time zone")
        );
        assert!(
            !zone_fits("US/Eastern", 40.7, -74.0),
            "areas IANA keeps only as links"
        );
        assert!(zone_fits("Etc/UTC", 0.0, 0.0));
        // A random draw is a whole character, and not always the same one.
        let draws: HashSet<String> = (0..20).map(|_| pack.draw_random().unwrap().name).collect();
        assert!(draws.len() > 1);
    }

    #[test]
    fn a_symbol_is_one_emoji_or_symbol() {
        for good in ["🦊", "★", "⚙️", "#️⃣", "👍🏽", "👩‍💻", "👨‍👩‍👧‍👦", "🇳🇿", "🏳️‍🌈", "♥"]
        {
            assert!(valid_symbol(good), "{good:?}");
        }
        for bad in [
            "",
            " ",
            "ab",
            "A",
            "7",
            "🦊🦊",
            "🇳🇿🇳",
            "\u{202E}★",
            "★\n",
            "\u{200D}",
            "🦊\u{200D}",
        ] {
            assert!(!valid_symbol(bad), "{bad:?}");
        }
        // Kept and read back; a damaged one is dropped, the persona kept.
        let mut persona = Persona::new(&pack(), None, false, &[]).unwrap();
        persona.symbol = "🦊".into();
        let back = Persona::from_stored(persona.stored().unwrap()).unwrap();
        assert_eq!(back.symbol, "🦊");
        persona.symbol = "\u{202E}evil".into();
        let back = Persona::from_stored(persona.stored().unwrap()).unwrap();
        assert_eq!(back.symbol, "");
    }
}
