//! Saving and filling logins (docs/specs/site-data-and-vault.md, "Saving" and "Filling").
//!
//! Saving: what the vault's part of the page agent says about a sign-in, turned into an offer to
//! save or update once the sign-in worked.
//!
//! A sign-in worked when, within a minute of its submit, the tab's next page shows no password
//! field, or the frame it was sent from loses its password fields without a new page. A new page
//! that still asks for a password is a failed sign-in, and nothing is offered. Only the frame's
//! real site counts, never what the page says; a cross-site frame's sign-in is not offered.
//!
//! Filling: a login field of a tab's top frame that takes the keyboard lists the logins saved
//! for the tab's site (its registrable domain), the tab's persona's first, then those of no
//! persona, then other personas' with "Open in" them. A pick fills the field (`fill.js`, in the
//! top frame only, never in a frame inside the page); a page of the site that asks for a password
//! offers "Sign in as" the persona's login. A site one edit away from a saved one (a look-alike)
//! lists nothing and shows a warning. In a sign-up or change form, the list's first row
//! suggests a strong password (the generator, as Settings › Vault sets it), which goes in the
//! form's new-password fields; the save offer after the sign-up keeps it.
//!
//! Identities: a contact or address field lists the saved details (Settings › Vault); a pick
//! fills the form's shown fields with them (`contact.js`), and sends nothing.
//!
//! Account names (personas.md, "Knowing the account name"): a login the vault saves or fills
//! in a tab names the account the tab's persona has on that site, before any page hint
//! ([`Logins::take_named`]).
//!
//! Settings › Vault (its own page's RPC only, D18): the master password, unlocking, import,
//! export and the health view ([`Logins::settings_rpc`]). A locked vault lists one row under a
//! login field, which opens Settings to unlock it.
//!
//! ponytail: the vault writes on the UI thread, a few milliseconds when the user clicks Save; a
//! thread of its own if unlocking with a master password (Argon2id, a quarter of a second)
//! comes to the shell.

use renegade_engine::{Frame, ViewId};
use renegade_store::Writer;
use renegade_vault::{
    Item, Login, Offer, Vault, agent::Heard, generator::Recipe, transfer::Imported,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

/// How long after its submit a sign-in may still be offered.
const PENDING_FOR: Duration = Duration::from_secs(60);
/// The shortest master password Settings takes.
const MASTER_MIN: usize = 8;
/// How long after a fill a login field taking the keyboard lists nothing.
const QUIET_AFTER_FILL: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Logins {
    /// `None` when it would not open (the error is logged at start).
    vault: Option<Vault>,
    /// "Never for this site", by registrable domain.
    never: HashSet<String>,
    /// Sign-ins sent and not yet known to have worked, by tab.
    pending: HashMap<ViewId, Pending>,
    /// The offer each tab shows.
    offers: HashMap<ViewId, Shown>,
    /// The sites the vault has logins for: for the look-alike check without decrypting it all.
    sites: Vec<String>,
    /// The logins the list over the tabs shows, for this tab, while it does, and the list's
    /// event that shows them.
    listing: Option<(ViewId, Vec<Row>, Value)>,
    /// A login was just filled in this tab: filling moves the keyboard between its fields,
    /// which must not bring the list back.
    filled: Option<(ViewId, Instant)>,
    /// The login "Sign in as" would use, by tab: the page asks for a password, and its persona
    /// has a login for the site.
    sign_in: HashMap<ViewId, (i64, String)>,
    /// The saved site the tab's site looks like, by tab.
    warnings: HashMap<ViewId, (String, String)>,
    /// What suggested passwords are made of.
    pub recipe: Recipe,
    /// The breach check (Settings › Vault, off by default, ARCHITECTURE §12): on or off, the
    /// range answers of the last check by hash prefix (`None`: it failed), the prefixes to
    /// fetch, and the fetches out by id.
    pub breach_on: bool,
    ranges: HashMap<String, Option<String>>,
    wanted: Vec<String>,
    asking: HashMap<u64, String>,
    /// Usernames the vault saved or filled since asked, by tab and site: the account the tab's
    /// persona has there.
    named: Vec<(ViewId, String, String)>,
}

/// The breach check's range service (Have I Been Pwned's Pwned Passwords): the app's own
/// service, as the packs source is, not a site's data. Asked for the first five hex characters
/// of a password's SHA-1, it answers with every breached hash that starts with them.
pub const BREACH_RANGE: &str = "https://api.pwnedpasswords.com/range/";

/// A row of the list.
enum Row {
    /// A strong new password.
    Suggest,
    /// A login, and the persona it belongs to if that is another than the tab's.
    Login { id: i64, other: Option<String> },
    /// Saved details for a contact or address form.
    Details(i64),
    /// The vault is locked: unlock it in Settings.
    Unlock,
}

/// What a pick in the list asks for.
pub enum Picked {
    /// Run this in the tab's top frame: it fills the login.
    Fill(String),
    /// Move the tab to this persona.
    OpenIn(String),
    /// Open Settings, where the vault unlocks.
    OpenSettings,
}

/// A sign-in: where it was sent from, and what.
struct Sent {
    site: String,
    origin: String,
    username: Zeroizing<String>,
    password: Zeroizing<String>,
    persona: Option<String>,
}

struct Pending {
    sent: Sent,
    frame: String,
    /// The tab has started a new page since.
    navigated: bool,
    at: Instant,
}

struct Shown {
    sent: Sent,
    /// Save, or Update the login with this id.
    update: Option<i64>,
}

impl Logins {
    pub fn new(vault: Option<Vault>, never: Vec<String>) -> Self {
        let mut vault = vault;
        let sites = match vault.as_mut().map(Vault::sites) {
            Some(Ok(sites)) => sites,
            Some(Err(e)) => {
                log::warn!("the vault's sites could not be read: {e}");
                Vec::new()
            }
            None => Vec::new(),
        };
        Self {
            vault,
            never: never.into_iter().collect(),
            sites,
            ..Self::default()
        }
    }

    /// A login field of `view`'s top frame took the keyboard, on `page`: the rows to list, in
    /// order (a strong password if its form asks for a `new` one, then the tab's persona's
    /// logins, then no persona's, both by last use, then other personas', which `label` names),
    /// as the list's event. `None` if there is nothing to list; a look-alike site with no
    /// logins of its own gets its warning.
    pub fn focus(
        &mut self,
        view: ViewId,
        page: &str,
        persona: Option<&str>,
        new: bool,
        label: impl Fn(&str) -> String,
    ) -> Option<Value> {
        if (self.filled).is_some_and(|(v, at)| v == view && at.elapsed() < QUIET_AFTER_FILL) {
            return None;
        }
        let site = renegade_shield::site(page)?;
        let page_origin = origin(page)?;
        let vault = self.vault.as_mut()?;
        if vault.is_locked() {
            return Some(self.locked_row(view));
        }
        let mut items = match vault.logins_for(&site) {
            Ok(items) => items,
            Err(e) => {
                log::warn!("the vault could not list logins: {e}");
                return None;
            }
        };
        if items.is_empty() {
            let like = self
                .sites
                .iter()
                .find(|s| renegade_vault::looks_like(&site, s));
            if let Some(like) = like {
                self.warnings.insert(view, (site.clone(), like.clone()));
            }
            if !new {
                return None;
            }
        }
        let other = |item: &Item| match &item.login.persona {
            Some(p) if Some(p.as_str()) != persona => Some(p.clone()),
            _ => None,
        };
        let group = |item: &Item| match (&item.login.persona, other(item)) {
            (_, Some(_)) => 2,
            (None, _) => 1,
            (Some(_), None) => 0,
        };
        items.sort_by_key(|item| (group(item), std::cmp::Reverse(item.last_used), item.id));
        let suggest = new.then(|| {
            let hint = format!(
                "{} characters, kept when you save the login",
                self.recipe.length
            );
            json!({ "kind": "generate", "title": "Suggest a strong password", "url": hint })
        });
        let rows: Vec<Value> = (suggest.into_iter())
            .chain(items.iter().map(|item| {
                let login = &item.login;
                json!({
                    "kind": "login",
                    "title": if login.username.is_empty() { "(no username)" } else { &login.username },
                    // The exact origin, where it is not the page's.
                    "url": if login.origin == page_origin { "" } else { &login.origin },
                    "open": other(item).map(|p| format!("Open in {}", label(&p))),
                })
            }))
            .collect();
        let suggest = new.then_some(Row::Suggest);
        let listed = (suggest.into_iter())
            .chain(items.iter().map(|item| Row::Login {
                id: item.id,
                other: other(item),
            }))
            .collect();
        let event = json!({ "type": "rows", "rows": rows, "selected": null });
        self.listing = Some((view, listed, event.clone()));
        Some(event)
    }

    /// The one row a locked vault lists.
    fn locked_row(&mut self, view: ViewId) -> Value {
        let row = json!({ "kind": "unlock", "title": "The vault is locked", "url": "Unlock it in Settings" });
        let event = json!({ "type": "rows", "rows": [row], "selected": null });
        self.listing = Some((view, vec![Row::Unlock], event.clone()));
        event
    }

    /// A contact or address field of `view`'s top frame took the keyboard: the saved details to
    /// list, as the list's event, or `None` if there are none.
    pub fn focus_contact(&mut self, view: ViewId) -> Option<Value> {
        if (self.filled).is_some_and(|(v, at)| v == view && at.elapsed() < QUIET_AFTER_FILL) {
            return None;
        }
        if self.vault.as_mut()?.is_locked() {
            return Some(self.locked_row(view));
        }
        let identities = match self.vault.as_mut()?.identities() {
            Ok(identities) if !identities.is_empty() => identities,
            Ok(_) => return None,
            Err(e) => {
                log::warn!("the vault could not list saved details: {e}");
                return None;
            }
        };
        let rows: Vec<Value> = (identities.iter())
            .map(|(_, details)| {
                let hint = [&details.email, &details.city]
                    .into_iter()
                    .find(|s| !s.is_empty());
                json!({ "kind": "details", "title": details.label, "url": hint })
            })
            .collect();
        let listed = identities.iter().map(|(id, _)| Row::Details(*id)).collect();
        let event = json!({ "type": "rows", "rows": rows, "selected": null });
        self.listing = Some((view, listed, event.clone()));
        Some(event)
    }

    /// The saved details, for Settings › Vault (its own page only: they are real details).
    pub fn identities(&mut self) -> Value {
        let Some(Ok(identities)) = self.vault.as_mut().map(Vault::identities) else {
            return json!([]);
        };
        let rows = identities.iter().map(|(id, details)| {
            let mut row = serde_json::to_value(details).unwrap_or_default();
            row["id"] = json!(id);
            row
        });
        Value::Array(rows.collect())
    }

    /// Saves details from Settings, checked ([`renegade_vault::Identity::checked`]).
    pub fn add_identity(&mut self, body: &Value) -> Result<(), &'static str> {
        let mut details = renegade_vault::Identity::default();
        for (name, field) in [
            ("label", &mut details.label),
            ("given_name", &mut details.given_name),
            ("family_name", &mut details.family_name),
            ("email", &mut details.email),
            ("phone", &mut details.phone),
            ("street", &mut details.street),
            ("city", &mut details.city),
            ("postcode", &mut details.postcode),
            ("region", &mut details.region),
            ("country", &mut details.country),
        ] {
            *field = body[name].as_str().unwrap_or_default().to_owned();
        }
        let details = details
            .checked()
            .ok_or("a label and one detail at least, each one line of 256 characters at most")?;
        let vault = self.vault.as_mut().ok_or("the vault is not open")?;
        vault
            .add_identity(&details)
            .map(|_| ())
            .map_err(|_| "the vault could not save them")
    }

    /// Deletes saved details: only details, never a login, by that id.
    pub fn delete_identity(&mut self, id: i64) -> bool {
        let Some(vault) = self.vault.as_mut() else {
            return false;
        };
        let known = vault
            .identities()
            .is_ok_and(|all| all.iter().any(|(i, _)| *i == id));
        known && vault.delete(id).is_ok()
    }

    /// Settings › Vault's commands: `None` for another command. Every one answers `ok` or
    /// `error`; `downloads` is where exports go.
    pub fn settings_rpc(&mut self, command: &str, body: &Value, downloads: &Path) -> Option<Value> {
        let text = |name: &str| body[name].as_str().unwrap_or_default();
        let fail = |e: &str| json!({ "error": e });
        if !matches!(
            command,
            "vaultState"
                | "setMasterPassword"
                | "unlockVault"
                | "lockVault"
                | "importLogins"
                | "exportLogins"
                | "vaultHealth"
        ) {
            return None;
        }
        let Some(vault) = self.vault.as_mut() else {
            return Some(fail("the vault did not open (see the log)"));
        };
        let reply = match command {
            "setMasterPassword" => {
                let new = body["new"].as_str();
                if new.is_some_and(|new| new.chars().count() < MASTER_MIN) {
                    return Some(fail("a master password needs 8 characters at least"));
                }
                match vault.set_master_password(text("current"), new) {
                    Ok(()) => json!({ "ok": true }),
                    Err(renegade_vault::Error::WrongPassword) => {
                        fail("that is not the master password")
                    }
                    Err(renegade_vault::Error::Locked) => fail("unlock the vault first"),
                    Err(e) => fail(&e.to_string()),
                }
            }
            "unlockVault" => match vault.unlock(text("password")) {
                Ok(()) => {
                    self.sites = vault.sites().unwrap_or_default();
                    json!({ "ok": true })
                }
                Err(_) => fail("that is not the master password"),
            },
            "lockVault" => {
                vault.lock();
                json!({ "ok": true })
            }
            "importLogins" => match self.import(text("text"), text("passphrase")) {
                Ok((added, skipped)) => json!({ "ok": true, "added": added, "skipped": skipped }),
                Err(e) => fail(&e),
            },
            "exportLogins" => match self.export(
                text("kind"),
                text("password"),
                text("passphrase"),
                downloads,
            ) {
                Ok(path) => json!({ "ok": true, "path": path }),
                Err(e) => fail(&e),
            },
            "vaultHealth" => match vault.logins() {
                Ok(items) => {
                    let logins: Vec<Login> = items.into_iter().map(|item| item.login).collect();
                    let health = renegade_vault::transfer::health(&logins);
                    let poll = body["poll"].as_bool().unwrap_or(false);
                    let (breached, breach) = self.breach(&logins, !poll);
                    let rows: Vec<Value> = (logins.iter().zip(&health).zip(&breached))
                        .filter(|((_, h), b)| h.weak || h.reused > 0 || b.is_some_and(|b| b > 0))
                        .map(|((l, h), b)| {
                            json!({ "site": l.site, "username": l.username, "weak": h.weak, "reused": h.reused, "breached": b })
                        })
                        .collect();
                    json!({ "ok": true, "count": logins.len(), "rows": rows, "breach": breach })
                }
                Err(_) => fail("unlock the vault first"),
            },
            _ => {
                let locked = vault.is_locked();
                let count = if locked {
                    Value::Null
                } else {
                    json!(vault.logins().map_or(0, |l| l.len()))
                };
                json!({ "ok": true, "master": vault.has_master_password(), "locked": locked, "count": count })
            }
        };
        Some(reply)
    }

    /// The breach check over `logins`, if it is on: how many times a breach list has seen each
    /// one's password (`None` until its range came), and the check's state (`null` when off).
    /// A new check (`ask`) forgets the last one's answers and asks for each range not out yet;
    /// otherwise it only reads what came.
    fn breach(&mut self, logins: &[Login], ask: bool) -> (Vec<Option<u64>>, Value) {
        if !self.breach_on {
            return (vec![None; logins.len()], Value::Null);
        }
        if ask {
            self.ranges.clear();
        }
        let (mut counts, mut pending, mut failed) = (Vec::new(), 0, 0);
        for login in logins {
            let hash = renegade_vault::transfer::breach_hash(&login.password);
            let prefix = &hash[..5];
            counts.push(match self.ranges.get(prefix) {
                Some(Some(range)) => Some(renegade_vault::transfer::breach_count(range, &hash)),
                Some(None) => {
                    failed += 1;
                    None
                }
                None => {
                    let out = self
                        .asking
                        .values()
                        .chain(&self.wanted)
                        .any(|p| p == prefix);
                    if ask && !out {
                        self.wanted.push(prefix.to_owned());
                    }
                    if ask || out {
                        pending += 1;
                    }
                    None
                }
            });
        }
        (counts, json!({ "pending": pending, "failed": failed }))
    }

    /// The breach check's ranges to fetch now (each a hash prefix): the caller fetches
    /// [`BREACH_RANGE`] and the prefix, and says so with [`Logins::breach_asked`].
    pub fn breach_wanted(&mut self) -> Vec<String> {
        std::mem::take(&mut self.wanted)
    }

    pub fn breach_asked(&mut self, id: u64, prefix: String) {
        self.asking.insert(id, prefix);
    }

    /// A fetch ended: `false` if it was not the breach check's.
    pub fn breach_fetched(&mut self, id: u64, result: &Result<Vec<u8>, String>) -> bool {
        let Some(prefix) = self.asking.remove(&id) else {
            return false;
        };
        let range = (result.as_ref().ok()).and_then(|body| String::from_utf8(body.clone()).ok());
        if let Err(e) = result {
            log::warn!("the breach check's range did not come: {e}");
        }
        self.ranges.insert(prefix, range);
        true
    }

    /// Imports a CSV export of another password manager, or Renegade's encrypted export (with
    /// its passphrase): the logins not in the vault yet. Rows whose address is no web site are
    /// left out with the duplicates.
    fn import(&mut self, text: &str, passphrase: &str) -> Result<(usize, usize), String> {
        let vault = self.vault.as_mut().ok_or("the vault is not open")?;
        let mut unreadable = 0;
        let logins = match renegade_vault::transfer::open_export(text, passphrase) {
            Some(opened) => opened.map_err(|e| match e {
                renegade_vault::Error::WrongPassword => "that is not the file's passphrase".into(),
                e => e.to_string(),
            })?,
            None => {
                let read = renegade_vault::transfer::read_csv(text).map_err(|e| e.to_string())?;
                let logins = logins_of(&read);
                unreadable = read.len() - logins.len();
                logins
            }
        };
        let (added, skipped) = vault.import(&logins).map_err(|e| e.to_string())?;
        self.sites = vault.sites().unwrap_or_default();
        Ok((added, skipped + unreadable))
    }

    /// Another browser's saved passwords, read from its files (D156): added like a CSV's rows.
    /// (added, left out).
    pub fn import_read(&mut self, read: &[Imported]) -> Result<(usize, usize), String> {
        let vault = self.vault.as_mut().ok_or("the vault is not open")?;
        let logins = logins_of(read);
        let (added, skipped) = vault.import(&logins).map_err(|e| match e {
            renegade_vault::Error::Locked => "unlock the vault first".into(),
            e => e.to_string(),
        })?;
        self.sites = vault.sites().unwrap_or_default();
        Ok((added, skipped + read.len() - logins.len()))
    }

    /// Exports every login to a file in `downloads`: Chrome's CSV (`kind` `csv`, only with a
    /// master password set and given) or Renegade's encrypted file under `passphrase`. Returns
    /// the file's path.
    fn export(
        &mut self,
        kind: &str,
        password: &str,
        passphrase: &str,
        downloads: &Path,
    ) -> Result<String, String> {
        let vault = self.vault.as_mut().ok_or("the vault is not open")?;
        if kind == "csv" && !vault.has_master_password() {
            return Err("set a master password first: a CSV file shows every password".into());
        }
        let logins = vault.export(password).map_err(|e| match e {
            renegade_vault::Error::WrongPassword => "that is not the master password".to_owned(),
            e => e.to_string(),
        })?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let (name, contents) = match kind {
            "csv" => (
                format!("renegade-logins-{stamp}.csv"),
                renegade_vault::transfer::write_csv(&logins),
            ),
            _ => (
                format!("renegade-logins-{stamp}.renegade-vault.json"),
                Zeroizing::new(
                    renegade_vault::transfer::seal_export(&logins, passphrase)
                        .map_err(|e| e.to_string())?,
                ),
            ),
        };
        std::fs::create_dir_all(downloads).map_err(|e| e.to_string())?;
        let path = downloads.join(name);
        std::fs::write(&path, contents.as_bytes()).map_err(|e| e.to_string())?;
        log::info!("the vault exported {} logins", logins.len());
        Ok(path.display().to_string())
    }

    /// How many rows the list shows, if they are the vault's.
    pub fn listing(&self) -> Option<usize> {
        self.listing.as_ref().map(|(_, rows, _)| rows.len())
    }

    /// The list's rows, if they are the vault's: for the list's page as it loads.
    pub fn list_rows(&self) -> Option<Value> {
        self.listing.as_ref().map(|(_, _, event)| event.clone())
    }

    /// The list shows the address bar's rows now (a hidden list keeps its rows for a late pick).
    pub fn list_gone(&mut self) {
        self.listing = None;
    }

    /// Row `index` of the list was picked (its "Open in" part, if `open`), in a tab that shows
    /// `page` now.
    pub fn pick(&mut self, index: usize, open: bool, page: &str) -> Option<(ViewId, Picked)> {
        let (view, rows, _) = self.listing.take()?;
        let script = match rows.get(index)? {
            Row::Login {
                other: Some(persona),
                ..
            } if open => return Some((view, Picked::OpenIn(persona.clone()))),
            Row::Login { id, .. } => self.fill(view, *id, page, false)?,
            Row::Suggest => {
                let password = renegade_vault::generator::generate(self.recipe)?;
                renegade_vault::agent::new_password_script(&origin(page)?, &password)
            }
            Row::Unlock => return Some((view, Picked::OpenSettings)),
            Row::Details(id) => {
                let identities = self.vault.as_mut()?.identities().ok()?;
                let (_, details) = identities.iter().find(|(i, _)| i == id)?;
                renegade_vault::agent::contact_script(&origin(page)?, details)
            }
        };
        self.filled = Some((view, Instant::now()));
        Some((view, Picked::Fill(script)))
    }

    /// The script that fills login `id` in a tab showing `page`, if the login is for its site:
    /// checked again, as the tab may have gone elsewhere since the list showed.
    fn fill(&mut self, view: ViewId, id: i64, page: &str, submit: bool) -> Option<String> {
        let site = renegade_shield::site(page)?;
        let page_origin = origin(page)?;
        let vault = self.vault.as_mut()?;
        let items = vault.logins_for(&site).ok()?;
        let item = items.iter().find(|item| item.id == id)?;
        if let Err(e) = vault.mark_used(id) {
            log::warn!("the vault could not note a login's use: {e}");
        }
        let login = &item.login;
        if !login.username.is_empty() {
            self.named.push((view, site, login.username.clone()));
        }
        Some(renegade_vault::agent::fill_script(
            &page_origin,
            &login.username,
            &login.password,
            submit,
        ))
    }

    /// "Sign in as": the script that fills and sends `view`'s login, if it offers one.
    pub fn sign_in_as(&mut self, view: ViewId, page: &str) -> Option<String> {
        let (id, _) = self.sign_in.remove(&view)?;
        self.fill(view, id, page, true)
    }

    /// The usernames saved for `site`, for the site card (none with the vault closed).
    pub fn usernames(&mut self, site: &str) -> Vec<String> {
        let items = self.vault.as_mut().and_then(|v| v.logins_for(site).ok());
        let items = items.unwrap_or_default();
        items
            .into_iter()
            .map(|i| i.login.username.clone())
            .collect()
    }

    /// The accounts the vault named since last asked: (tab, site, username).
    pub fn take_named(&mut self) -> Vec<(ViewId, String, String)> {
        std::mem::take(&mut self.named)
    }

    /// For the shell: the showing tab's "Sign in as" name and look-alike warning.
    pub fn shell_tab(&self, view: Option<ViewId>) -> (Value, Value) {
        let Some(view) = view else {
            return (Value::Null, Value::Null);
        };
        let sign_in = (self.sign_in.get(&view)).map_or(Value::Null, |(_, name)| json!(name));
        let warning = (self.warnings.get(&view)).map_or(
            Value::Null,
            |(site, like)| json!({ "site": site, "like": like }),
        );
        (sign_in, warning)
    }

    /// A page of `view` asks for a password: "Sign in as" the login its persona used last on
    /// the site (one of no persona, if it has none of its own).
    fn signed_out(&mut self, view: ViewId, page: &str, persona: Option<&str>) {
        let (Some(site), Some(vault)) = (renegade_shield::site(page), self.vault.as_mut()) else {
            return;
        };
        let Ok(items) = vault.logins_for(&site) else {
            return;
        };
        let usable = |item: &&Item| match item.login.persona.as_deref() {
            None => true,
            mine => mine == persona,
        };
        let best = (items.iter().filter(usable))
            .max_by_key(|item| (item.login.persona.is_some(), item.last_used));
        if let Some(item) = best {
            let name = match item.login.username.is_empty() {
                true => site,
                false => item.login.username.clone(),
            };
            self.sign_in.insert(view, (item.id, name));
        }
    }

    /// A message of the vault's agent in `view`'s `frame`. `persona` is the tab's, `None` in a
    /// burner. True if the offer the tab shows changed.
    pub fn heard(
        &mut self,
        view: ViewId,
        frame: &Frame,
        heard: Heard,
        persona: Option<String>,
    ) -> bool {
        match heard {
            Heard::Submitted { username, password } => {
                let (Some(site), Some(origin)) =
                    (renegade_shield::site(&frame.url), origin(&frame.url))
                else {
                    return false;
                };
                let same_site = renegade_shield::site(&frame.page).as_ref() == Some(&site);
                if self.vault.is_none() || !same_site || self.never.contains(&site) {
                    return false;
                }
                let sent = Sent {
                    site,
                    origin,
                    username,
                    password,
                    persona,
                };
                let pending = Pending {
                    sent,
                    frame: frame.id.clone(),
                    navigated: false,
                    at: Instant::now(),
                };
                self.pending.insert(view, pending);
                false
            }
            Heard::Focus { .. } | Heard::Blur => false,
            Heard::Settled { password } => {
                // A page asking for a password: "Sign in as", where the persona has a login.
                let mut changed = false;
                if frame.main && password && !self.sign_in.contains_key(&view) {
                    self.signed_out(view, &frame.url, persona.as_deref());
                    changed = self.sign_in.contains_key(&view);
                }
                let Some(pending) = self.pending.get(&view) else {
                    return changed;
                };
                let worked = match (frame.main && pending.navigated, frame.id == pending.frame) {
                    // The page after the sign-in.
                    (true, _) => !password,
                    // The sign-in's own frame, its password fields gone.
                    (false, true) if !password => true,
                    _ => return changed,
                };
                let Some(pending) = self.pending.remove(&view) else {
                    return changed;
                };
                if !worked || pending.at.elapsed() > PENDING_FOR {
                    return changed;
                }
                self.offer(view, pending.sent) || changed
            }
        }
    }

    fn offer(&mut self, view: ViewId, sent: Sent) -> bool {
        let Some(vault) = &mut self.vault else {
            return false;
        };
        let update = match vault.offer(&sent.site, &sent.username, &sent.password) {
            Ok(Offer::Save) => None,
            Ok(Offer::Update(id)) => Some(id),
            Ok(Offer::Known(_)) => return false,
            Err(e) => {
                log::warn!("the vault could not look up a sign-in: {e}");
                return false;
            }
        };
        self.offers.insert(view, Shown { sent, update });
        true
    }

    pub fn page_started(&mut self, view: ViewId) {
        self.sign_in.remove(&view);
        self.warnings.remove(&view);
        if let Some(pending) = self.pending.get_mut(&view) {
            pending.navigated = true;
        }
    }

    pub fn closed(&mut self, view: ViewId) {
        self.pending.remove(&view);
        self.offers.remove(&view);
        self.sign_in.remove(&view);
        self.warnings.remove(&view);
    }

    /// The offer `view` shows, for the shell: never the password.
    pub fn shell(&self, view: Option<ViewId>) -> Value {
        match view.and_then(|view| self.offers.get(&view)) {
            Some(shown) => json!({
                "site": shown.sent.site,
                "username": *shown.sent.username,
                "update": shown.update.is_some(),
            }),
            None => Value::Null,
        }
    }

    /// The user's answer to `view`'s offer: `save` (or update), `never` for this site, or
    /// `dismiss`. True if there was an offer.
    pub fn answer(&mut self, view: ViewId, choice: &str, store: &Writer) -> bool {
        let Some(shown) = self.offers.remove(&view) else {
            return false;
        };
        let sent = shown.sent;
        match choice {
            "save" => {
                let Some(vault) = &mut self.vault else {
                    return true;
                };
                let login = Login {
                    site: sent.site,
                    origin: sent.origin,
                    username: sent.username.to_string(),
                    password: sent.password.to_string(),
                    persona: sent.persona,
                    notes: String::new(),
                };
                let site = login.site.clone();
                let saved = match shown.update {
                    Some(id) => vault.update(id, &login),
                    None => vault.add(&login).map(|_| ()),
                };
                match saved {
                    Ok(()) => {
                        if !login.username.is_empty() {
                            self.named
                                .push((view, site.clone(), login.username.clone()));
                        }
                        if !self.sites.contains(&site) {
                            self.sites.push(site);
                        }
                    }
                    Err(e) => log::warn!("the vault could not save a login: {e}"),
                }
            }
            "never" => {
                store.set_never_save(&sent.site, true);
                self.never.insert(sent.site);
            }
            _ => {}
        }
        true
    }
}

#[cfg(test)]
impl Logins {
    /// How many logins the vault has for `site`.
    pub fn saved(&mut self, site: &str) -> usize {
        self.usernames(site).len()
    }
}

/// `scheme://host[:port]` of an `http` or `https` URL.
/// The logins of rows read from an export or a browser: those whose address is a web site. They
/// belong to no persona.
fn logins_of(read: &[Imported]) -> Vec<Login> {
    (read.iter())
        .filter_map(|r| {
            Some(Login {
                site: renegade_shield::site(&r.url)?,
                origin: origin(&r.url)?,
                username: r.username.to_string(),
                password: r.password.to_string(),
                persona: None,
                notes: r.notes.to_string(),
            })
        })
        .collect()
}

fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    (!host.is_empty()).then(|| format!("{scheme}://{host}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use renegade_vault::MemoryKeystore;

    const A: ViewId = ViewId(1);

    fn logins() -> Logins {
        let vault = Vault::open(std::path::Path::new(":memory:"), &MemoryKeystore::default());
        Logins::new(Some(vault.unwrap()), Vec::new())
    }

    fn frame(id: &str, url: &str, page: &str) -> Frame {
        Frame {
            id: id.into(),
            url: url.into(),
            main: url == page && id == "main",
            page: page.into(),
        }
    }

    fn submitted(password: &str) -> Heard {
        Heard::Submitted {
            username: Zeroizing::new("me@example.test".into()),
            password: Zeroizing::new(password.into()),
        }
    }

    const PAGE: &str = "https://accounts.site.test/login";

    fn sign_in(logins: &mut Logins, password: &str) -> bool {
        let main = frame("main", PAGE, PAGE);
        logins.heard(A, &main, submitted(password), Some("tabs".into()));
        logins.page_started(A);
        let next = frame("main", "https://site.test/home", "https://site.test/home");
        logins.heard(A, &next, Heard::Settled { password: false }, None)
    }

    #[test]
    fn a_sign_in_that_worked_is_offered_and_saved_with_its_persona() {
        let (mut logins, store) = (logins(), memory());
        assert!(sign_in(&mut logins, "pw"));
        let shown = logins.shell(Some(A));
        assert_eq!(shown["site"], "site.test");
        assert_eq!(shown["username"], "me@example.test");
        assert_eq!(shown["update"], false);
        assert!(!shown.to_string().contains("pw"));
        assert_eq!(logins.shell(Some(ViewId(2))), Value::Null);

        assert!(logins.answer(A, "save", &store));
        assert_eq!(logins.shell(Some(A)), Value::Null);
        let named = vec![(A, "site.test".to_owned(), "me@example.test".to_owned())];
        assert_eq!(logins.take_named(), named);
        assert!(logins.take_named().is_empty());
        let saved = logins
            .vault
            .as_mut()
            .unwrap()
            .logins_for("site.test")
            .unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].login.origin, "https://accounts.site.test");
        assert_eq!(saved[0].login.persona.as_deref(), Some("tabs"));

        // The same again: nothing; a new password: Update.
        assert!(!sign_in(&mut logins, "pw"));
        assert!(sign_in(&mut logins, "new"));
        assert_eq!(logins.shell(Some(A))["update"], true);
        logins.answer(A, "save", &store);
        let saved = logins
            .vault
            .as_mut()
            .unwrap()
            .logins_for("site.test")
            .unwrap();
        assert_eq!((saved.len(), saved[0].login.password.as_str()), (1, "new"));
    }

    #[test]
    fn a_new_page_that_still_asks_for_the_password_is_a_failed_sign_in() {
        let mut logins = logins();
        let main = frame("main", PAGE, PAGE);
        logins.heard(A, &main, submitted("wrong"), None);
        logins.page_started(A);
        assert!(!logins.heard(A, &main, Heard::Settled { password: true }, None));
        // And the pending sign-in is gone.
        assert!(!logins.heard(A, &main, Heard::Settled { password: false }, None));
    }

    #[test]
    fn a_sign_in_without_a_new_page_counts_once_its_password_field_goes() {
        let mut logins = logins();
        let main = frame("main", PAGE, PAGE);
        logins.heard(A, &main, submitted("pw"), None);
        // Another frame's word does not count, nor the field still showing.
        let other = frame("ad", "https://site.test/frame", PAGE);
        assert!(!logins.heard(A, &other, Heard::Settled { password: false }, None));
        assert!(!logins.heard(A, &main, Heard::Settled { password: true }, None));
        assert!(logins.heard(A, &main, Heard::Settled { password: false }, None));
    }

    #[test]
    fn cross_site_frames_and_never_sites_are_not_offered() {
        let (mut logins, store) = (logins(), memory());
        let frame_of_another = frame("f", "https://login.other.test/", PAGE);
        logins.heard(A, &frame_of_another, submitted("pw"), None);
        logins.page_started(A);
        let next = frame("main", "https://site.test/", "https://site.test/");
        assert!(!logins.heard(A, &next, Heard::Settled { password: false }, None));

        assert!(sign_in(&mut logins, "pw"));
        assert!(logins.answer(A, "never", &store));
        assert!(!sign_in(&mut logins, "pw"));
        assert!(!logins.answer(A, "save", &store));
    }

    /// Logins with a vault holding `saved`: (site, username, persona).
    fn with(saved: &[(&str, &str, Option<&str>)]) -> Logins {
        let mut vault =
            Vault::open(std::path::Path::new(":memory:"), &MemoryKeystore::default()).unwrap();
        for (site, username, persona) in saved {
            let login = Login {
                site: site.to_string(),
                origin: format!("https://{site}"),
                username: username.to_string(),
                password: format!("{username}-pw"),
                persona: persona.map(str::to_owned),
                notes: String::new(),
            };
            vault.add(&login).unwrap();
        }
        Logins::new(Some(vault), Vec::new())
    }

    fn titles(event: &Value) -> Vec<(String, Value)> {
        (event["rows"].as_array().unwrap().iter())
            .map(|r| (r["title"].as_str().unwrap().to_owned(), r["open"].clone()))
            .collect()
    }

    #[test]
    fn the_list_puts_the_personas_login_first_and_offers_the_others_in_theirs() {
        let mut logins = with(&[
            ("site.test", "work", Some("w")),
            ("site.test", "anyone", None),
            ("site.test", "home", Some("h")),
            ("other.test", "elsewhere", Some("h")),
        ]);
        let label = |id: &str| format!("{id}!");
        let event = logins
            .focus(A, "https://site.test/login", Some("h"), false, label)
            .unwrap();
        assert_eq!(
            titles(&event),
            [
                ("home".into(), Value::Null),
                ("anyone".into(), Value::Null),
                ("work".into(), json!("Open in w!")),
            ]
        );
        assert_eq!(event["rows"][0]["url"], "");
        // On another origin of the site, the login's own origin shows.
        let event = logins
            .focus(A, "https://www.site.test/", Some("h"), false, label)
            .unwrap();
        assert_eq!(event["rows"][0]["url"], "https://site.test");
        assert!(!event.to_string().contains("-pw"));
        assert_eq!(logins.listing(), Some(3));

        // "Open in" moves the tab; a pick of the row fills.
        let page = "https://site.test/login";
        match logins.pick(2, true, page) {
            Some((A, Picked::OpenIn(persona))) => assert_eq!(persona, "w"),
            _ => panic!("not Open in"),
        }
        assert_eq!(logins.listing(), None);
        logins.focus(A, page, Some("h"), false, label).unwrap();
        match logins.pick(0, false, page) {
            Some((A, Picked::Fill(script))) => {
                assert!(
                    script.ends_with(r#"("https://site.test", "home", "home-pw", false, false)"#)
                );
            }
            _ => panic!("no fill"),
        }
        // Filling moves the keyboard: no list for a moment.
        assert!(logins.focus(A, page, Some("h"), false, label).is_none());
    }

    #[test]
    fn a_pick_fills_only_on_the_logins_site() {
        let mut logins = with(&[("site.test", "me", None)]);
        logins
            .focus(A, "https://site.test/", None, false, str::to_owned)
            .unwrap();
        // The tab went elsewhere before the pick.
        assert!(logins.pick(0, false, "https://evil.test/").is_none());
        assert!(
            logins
                .focus(A, "https://nothing-saved.test/", None, false, str::to_owned)
                .is_none()
        );
    }

    #[test]
    fn a_look_alike_site_lists_nothing_and_is_warned_about() {
        let mut logins = with(&[("example.test", "me", None)]);
        assert!(
            logins
                .focus(A, "https://examp1e.test/", None, false, str::to_owned)
                .is_none()
        );
        assert_eq!(
            logins.shell_tab(Some(A)).1,
            json!({ "site": "examp1e.test", "like": "example.test" })
        );
        logins.page_started(A);
        assert_eq!(logins.shell_tab(Some(A)).1, Value::Null);
    }

    #[test]
    fn a_page_asking_for_the_password_offers_sign_in_as_the_personas_login() {
        let mut logins = with(&[
            ("site.test", "work", Some("w")),
            ("site.test", "home", Some("h")),
        ]);
        let page = "https://site.test/login";
        let main = frame("main", page, page);
        assert!(logins.heard(
            A,
            &main,
            Heard::Settled { password: true },
            Some("h".into())
        ));
        assert_eq!(logins.shell_tab(Some(A)).0, "home");
        let script = logins.sign_in_as(A, page).unwrap();
        assert!(script.ends_with(r#"("https://site.test", "home", "home-pw", true, false)"#));
        assert_eq!(logins.shell_tab(Some(A)).0, Value::Null);
        // A persona with no login there: nothing.
        let mut logins = with(&[("site.test", "work", Some("w"))]);
        assert!(!logins.heard(
            A,
            &main,
            Heard::Settled { password: true },
            Some("h".into())
        ));
    }

    #[test]
    fn a_new_password_form_suggests_a_strong_password_first() {
        let mut logins = with(&[("site.test", "me", None)]);
        let page = "https://site.test/join";
        let event = logins.focus(A, page, None, true, str::to_owned).unwrap();
        assert_eq!(event["rows"][0]["kind"], "generate");
        assert_eq!(event["rows"][1]["title"], "me");
        let Some((A, Picked::Fill(script))) = logins.pick(0, false, page) else {
            panic!("no new password");
        };
        // `("https://site.test", "", "<20 characters>", false, true)`
        let args = script.rsplit_once(")(").unwrap().1;
        assert!(args.starts_with(r#""https://site.test", "", ""#));
        assert!(args.ends_with(r#"", false, true)"#));
        assert_eq!(
            args.len(),
            r#""https://site.test", "", "", false, true)"#.len() + 20
        );

        // A site with nothing saved: the suggestion alone; nothing for a sign-in form.
        let other = "https://other.test/join";
        let event = logins
            .focus(ViewId(2), other, None, true, str::to_owned)
            .unwrap();
        assert_eq!(event["rows"].as_array().unwrap().len(), 1);
        assert!(
            logins
                .focus(ViewId(2), other, None, false, str::to_owned)
                .is_none()
        );
    }

    #[test]
    fn a_contact_field_lists_the_saved_details_and_a_pick_fills_them() {
        let mut logins = with(&[]);
        assert!(
            logins.focus_contact(A).is_none(),
            "nothing saved, nothing listed"
        );
        let mut home = renegade_vault::Identity::default();
        home.label = "Home".into();
        home.city = "Testville".into();
        logins.vault.as_mut().unwrap().add_identity(&home).unwrap();
        let event = logins.focus_contact(A).unwrap();
        assert_eq!(event["rows"][0]["title"], "Home");
        assert_eq!(event["rows"][0]["url"], "Testville");
        let page = "https://shop.test/checkout";
        let Some((A, Picked::Fill(script))) = logins.pick(0, false, page) else {
            panic!("no fill");
        };
        assert!(script.starts_with("(// Fills saved details"));
        assert!(script.contains(r#"("https://shop.test", {"label":"Home","#));
        assert!(script.contains(r#""city":"Testville""#));
    }

    #[test]
    fn settings_add_list_and_delete_details_but_no_login() {
        let mut logins = with(&[("site.test", "me", None)]);
        let body = json!({ "label": " Work ", "email": "me@work.test", "street": "1 Lane" });
        logins.add_identity(&body).unwrap();
        assert!(logins.add_identity(&json!({ "label": "Empty" })).is_err());
        assert!(
            logins
                .add_identity(&json!({ "label": "x", "city": "a\nb" }))
                .is_err()
        );
        let listed = logins.identities();
        assert_eq!(listed[0]["label"], "Work");
        assert_eq!(listed[0]["street"], "1 Lane");
        let login = logins.vault.as_mut().unwrap().logins().unwrap()[0].id;
        assert!(!logins.delete_identity(login));
        assert_eq!(logins.saved("site.test"), 1);
        assert!(logins.delete_identity(listed[0]["id"].as_i64().unwrap()));
        assert_eq!(logins.identities(), json!([]));
    }

    #[test]
    fn settings_import_export_and_check_the_vault() {
        let dir =
            std::env::temp_dir().join(format!("renegade-vault-export-{}", std::process::id()));
        let mut logins = with(&[]);
        let rpc = |logins: &mut Logins, command: &str, body: Value| {
            logins.settings_rpc(command, &body, &dir).unwrap()
        };
        assert!(logins.settings_rpc("get", &json!({}), &dir).is_none());
        let chrome = include_str!("../../../tests/fixtures/vault/chrome.csv");
        let imported = rpc(&mut logins, "importLogins", json!({ "text": chrome }));
        assert_eq!(
            (imported["added"].as_u64(), imported["skipped"].as_u64()),
            (Some(3), Some(1))
        );
        assert_eq!(rpc(&mut logins, "vaultState", json!({}))["count"], 3);
        // Imported logins fill: the site is the registrable domain of each address.
        assert!(
            logins
                .focus(A, "https://site.test/", None, false, str::to_owned)
                .is_some()
        );
        logins.list_gone();

        // A CSV file shows every password: not without a master password.
        let csv = json!({ "kind": "csv", "password": "" });
        assert!(rpc(&mut logins, "exportLogins", csv).get("error").is_some());
        let short = json!({ "current": "", "new": "short" });
        assert!(
            rpc(&mut logins, "setMasterPassword", short)
                .get("error")
                .is_some()
        );
        let set = json!({ "current": "", "new": "master pass" });
        assert_eq!(rpc(&mut logins, "setMasterPassword", set)["ok"], true);
        let wrong = json!({ "kind": "csv", "password": "nope" });
        assert!(
            rpc(&mut logins, "exportLogins", wrong)
                .get("error")
                .is_some()
        );
        let csv = json!({ "kind": "csv", "password": "master pass" });
        let path = rpc(&mut logins, "exportLogins", csv)["path"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("ada@site.test")
        );
        let sealed = json!({ "kind": "encrypted", "password": "master pass", "passphrase": "file passphrase" });
        let path = rpc(&mut logins, "exportLogins", sealed)["path"]
            .as_str()
            .unwrap()
            .to_owned();
        let file = std::fs::read_to_string(&path).unwrap();
        assert!(!file.contains("ada@site.test"));

        // Health: nothing reused, nothing weak (the rules are tested in renegade-vault).
        let health = rpc(&mut logins, "vaultHealth", json!({}));
        assert_eq!(health["count"], 3);
        assert_eq!(health["rows"], json!([]));

        // Locked: one row under a login field, which opens Settings; unlocked with the password.
        assert_eq!(rpc(&mut logins, "lockVault", json!({}))["ok"], true);
        assert_eq!(rpc(&mut logins, "vaultState", json!({}))["locked"], true);
        let event = logins
            .focus(A, "https://site.test/", None, false, str::to_owned)
            .unwrap();
        assert_eq!(event["rows"][0]["kind"], "unlock");
        assert!(matches!(
            logins.pick(0, false, "https://site.test/"),
            Some((A, Picked::OpenSettings))
        ));
        let bad = json!({ "password": "nope" });
        assert!(rpc(&mut logins, "unlockVault", bad).get("error").is_some());
        let good = json!({ "password": "master pass" });
        assert_eq!(rpc(&mut logins, "unlockVault", good)["ok"], true);

        // The encrypted file into another vault: with its passphrase only.
        let mut other = with(&[]);
        let wrong = json!({ "text": file, "passphrase": "not it" });
        assert!(
            rpc(&mut other, "importLogins", wrong)
                .get("error")
                .is_some()
        );
        let right = json!({ "text": file, "passphrase": "file passphrase" });
        assert_eq!(rpc(&mut other, "importLogins", right)["added"], 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_breach_check_asks_by_hash_prefix_only_when_on() {
        let dir = std::env::temp_dir();
        let mut logins = with(&[("a.test", "ada", None), ("b.test", "bob", None)]);
        let health = |logins: &mut Logins, poll: bool| {
            logins
                .settings_rpc("vaultHealth", &json!({ "poll": poll }), &dir)
                .unwrap()
        };
        // Off (the default): nothing asked.
        assert_eq!(health(&mut logins, false)["breach"], Value::Null);
        assert!(logins.breach_wanted().is_empty());

        logins.breach_on = true;
        assert_eq!(health(&mut logins, false)["breach"]["pending"], 2);
        let wanted = logins.breach_wanted();
        let ada = renegade_vault::transfer::breach_hash("ada-pw");
        let bob = renegade_vault::transfer::breach_hash("bob-pw");
        assert_eq!(wanted, [ada[..5].to_owned(), bob[..5].to_owned()]);
        // A poll while they are out asks for nothing more.
        logins.breach_asked(7, wanted[0].clone());
        logins.breach_asked(8, wanted[1].clone());
        assert_eq!(health(&mut logins, true)["breach"]["pending"], 2);
        assert!(logins.breach_wanted().is_empty());

        assert!(!logins.breach_fetched(9, &Ok(Vec::new())));
        let range = format!("{}:42\n", &ada[5..]);
        assert!(logins.breach_fetched(7, &Ok(range.into_bytes())));
        assert!(logins.breach_fetched(8, &Err("offline".into())));
        let reply = health(&mut logins, true);
        assert_eq!(reply["breach"], json!({ "pending": 0, "failed": 1 }));
        assert_eq!(reply["rows"][0]["site"], "a.test");
        assert_eq!(reply["rows"][0]["breached"], 42);
        assert_eq!(reply["rows"][1]["breached"], Value::Null);
    }

    #[test]
    fn origins() {
        assert_eq!(
            origin("https://u:p@a.test:8443/x?y#z").as_deref(),
            Some("https://a.test:8443")
        );
        assert_eq!(origin("http://a.test").as_deref(), Some("http://a.test"));
        assert_eq!(origin("file:///c:/x"), None);
        assert_eq!(origin("https:///x"), None);
    }

    fn memory() -> Writer {
        renegade_store::Store::open_in_memory()
            .unwrap()
            .into_writer()
    }
}
