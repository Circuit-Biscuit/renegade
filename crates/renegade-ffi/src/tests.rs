//! The FFI surface on the host: what the Kotlin side will call, called from Rust.

use super::*;
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::path::Path;

/// A fresh folder for one test.
fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("renegade-ffi-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

fn request(url: &str, page: &str, kind: ResourceKind) -> ShieldRequest {
    ShieldRequest {
        url: url.into(),
        method: "GET".into(),
        source: page.into(),
        page: page.into(),
        kind,
    }
}

#[test]
fn shield_blocks_what_the_rules_say_and_never_a_page() {
    let shield = Shield::from_rules("||ads.example^\n".into());
    let page = "https://news.example/";
    let ad = request("https://ads.example/ad.js", page, ResourceKind::Script);
    assert_eq!(shield.check(ad.clone()), ShieldVerdict::Block);
    let own = shield.check(request(
        "https://news.example/app.js",
        page,
        ResourceKind::Script,
    ));
    assert!(!matches!(
        own,
        ShieldVerdict::Block | ShieldVerdict::StandIn { .. }
    ));
    let document = request("https://ads.example/", "", ResourceKind::MainFrame);
    assert!(!matches!(shield.check(document), ShieldVerdict::Block));

    shield.set_paused("news.example".into(), true);
    assert_ne!(shield.check(ad), ShieldVerdict::Block);
}

#[test]
fn shield_answers_a_redirect_rule_with_its_stand_in() {
    let shield = Shield::from_rules("||ads.example/pixel.gif$image,redirect=1x1.gif\n".into());
    let stand_ins = include_str!("../../../packs/shield-core/stand-ins.json");
    shield.set_stand_ins(stand_ins.into()).unwrap();
    let pixel = request(
        "https://ads.example/pixel.gif",
        "https://news.example/",
        ResourceKind::Image,
    );
    match shield.check(pixel) {
        ShieldVerdict::StandIn { mime, body } => {
            assert_eq!(mime, "image/gif");
            assert!(!body.is_empty());
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        shield.set_stand_ins("not json".into()),
        Err(RenegadeError::Invalid(_))
    ));
}

#[test]
fn shield_compiles_the_default_lists_once_and_reuses_the_cache() {
    let dir = scratch("lists");
    let index = r#"{"lists": [
        {"id": "one", "name": "One", "url": "https://lists.example/one.txt", "default": true},
        {"id": "two", "name": "Two", "url": "https://lists.example/two.txt", "default": false}
    ]}"#;
    std::fs::write(dir.join("one.txt"), "[Adblock Plus 2.0]\n||ads.example^\n").unwrap();
    std::fs::write(dir.join("two.txt"), "[Adblock Plus 2.0]\n||news.example^\n").unwrap();
    let page = "https://news.example/";
    for _ in 0..2 {
        let shield = Shield::from_lists(text(&dir), index.into()).unwrap();
        let ad = request("https://ads.example/a.js", page, ResourceKind::Script);
        assert_eq!(shield.check(ad), ShieldVerdict::Block);
        // `two` is off by default.
        let own = request("https://news.example/a.js", page, ResourceKind::Script);
        assert_ne!(shield.check(own), ShieldVerdict::Block);
        assert!(dir.join("engine.dat").exists());
    }
    assert!(matches!(
        Shield::from_lists(text(&dir), "{}".into()),
        Err(RenegadeError::Invalid(_))
    ));
}

struct Signer(Ed25519KeyPair);

impl Signer {
    fn new() -> Self {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        Self(Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap())
    }
    fn key(&self) -> [u8; 32] {
        self.0.public_key().as_ref().try_into().unwrap()
    }
    /// A manifest of `name` at `version` with one file, signed: (manifest, signature, files).
    fn pack(
        &self,
        name: &str,
        version: u64,
        body: &[u8],
    ) -> (Vec<u8>, Vec<u8>, HashMap<String, Vec<u8>>) {
        let manifest = format!(
            r#"{{"name":"{name}","version":{version},"files":[{{"path":"data.json","size":{},"hash":"{}"}}]}}"#,
            body.len(),
            renegade_updater::hash(body),
        )
        .into_bytes();
        let signature = self.0.sign(&manifest).as_ref().to_vec();
        let files = HashMap::from([("data.json".to_owned(), body.to_vec())]);
        (manifest, signature, files)
    }
}

#[test]
fn packs_install_only_what_the_key_signed_and_roll_back() {
    // The real key reads.
    let dir = scratch("packs");
    Packs::open(text(&dir), "0.1.0".into()).unwrap();

    let signer = Signer::new();
    let packs = Packs::with_keys(text(&dir), vec![signer.key()], "0.1.0".into());
    assert_eq!(packs.version("sites".into()), None);
    assert_eq!(packs.files("sites".into()).unwrap(), None);

    let (manifest, signature, files) = signer.pack("sites", 1, b"{\"v\":1}");
    let checked = packs
        .verify("sites".into(), manifest.clone(), signature.clone())
        .unwrap();
    assert_eq!((checked.name.as_str(), checked.version), ("sites", 1));
    assert_eq!(checked.files[0].path, "data.json");
    let installed = packs.install("sites".into(), manifest.clone(), signature.clone(), files);
    assert_eq!(installed.unwrap(), 1);
    assert_eq!(packs.version("sites".into()), Some(1));
    let files = packs.files("sites".into()).unwrap().unwrap();
    assert_eq!(files["data.json"], b"{\"v\":1}");

    // Another key's signature, another pack's name, a file that is not the one signed.
    let other = Signer::new();
    let (forged, forged_sig, forged_files) = other.pack("sites", 2, b"{}");
    let refused = packs.install("sites".into(), forged, forged_sig, forged_files);
    assert!(matches!(refused, Err(RenegadeError::Invalid(_))));
    let refused = packs.verify("lists".into(), manifest, signature);
    assert!(matches!(refused, Err(RenegadeError::Invalid(_))));
    let (manifest, signature, mut files) = signer.pack("sites", 2, b"{\"v\":2}");
    files.insert("data.json".into(), b"{\"v\":3}".to_vec());
    let refused = packs.install("sites".into(), manifest, signature, files);
    assert!(matches!(refused, Err(RenegadeError::Invalid(_))));
    assert_eq!(packs.version("sites".into()), Some(1));

    let (manifest, signature, files) = signer.pack("sites", 2, b"{\"v\":2}");
    packs
        .install("sites".into(), manifest, signature, files)
        .unwrap();
    assert!(packs.roll_back("sites".into()).unwrap());
    assert_eq!(packs.version("sites".into()), Some(1));
    assert!(packs.roll_back("sites".into()).unwrap());
    assert_eq!(packs.version("sites".into()), None);
    assert!(!packs.roll_back("sites".into()).unwrap());
}

#[test]
fn persona_storage_names_are_persona_ids_only() {
    assert_eq!(persona_storage_name("tabs".into()).unwrap(), "tabs");
    assert_eq!(persona_storage_name("a1b2c3d4".into()).unwrap(), "a1b2c3d4");
    for refused in ["", "Default", "default", "../tabs", "Tabs", "a/b", "nul"] {
        assert!(
            matches!(
                persona_storage_name(refused.into()),
                Err(RenegadeError::Invalid(_))
            ),
            "{refused}"
        );
    }
}

#[test]
fn persona_data_store_ids_are_stable_uuids_of_persona_ids_only() {
    let tabs = persona_data_store_id("tabs".into()).unwrap();
    assert_eq!(tabs, persona_data_store_id("tabs".into()).unwrap());
    assert_ne!(tabs, persona_data_store_id("a1b2c3d4".into()).unwrap());
    let groups: Vec<&str> = tabs.split('-').collect();
    let lengths: Vec<usize> = groups.iter().map(|g| g.len()).collect();
    assert_eq!(lengths, [8, 4, 4, 4, 12], "{tabs}");
    assert!(
        tabs.bytes()
            .all(|b| b == b'-' || b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert!(groups[2].starts_with('8'), "version 8: {tabs}");
    assert!(
        matches!(groups[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'),
        "variant: {tabs}"
    );
    assert!(matches!(
        persona_data_store_id("Default".into()),
        Err(RenegadeError::Invalid(_))
    ));
}

#[test]
fn content_rule_lists_come_from_the_default_lists_without_the_wall_loaders() {
    let dir = scratch("content-rules");
    let index = r#"{"lists": [
        {"id": "one", "name": "One", "url": "https://lists.example/one.txt", "default": true},
        {"id": "two", "name": "Two", "url": "https://lists.example/two.txt", "default": false}
    ]}"#;
    let one = "[Adblock Plus 2.0]\n||ads.example^\n||walls.example^\nnews.example##.ad\n";
    std::fs::write(dir.join("one.txt"), one).unwrap();
    std::fs::write(dir.join("two.txt"), "[Adblock Plus 2.0]\n||off.example^\n").unwrap();
    let lists = content_rule_lists(text(&dir), index.into(), "walls.example\n".into()).unwrap();
    assert_eq!(lists.len(), 1);
    let rules = &lists[0];
    assert!(rules.contains(r"ads\\.example"), "{rules}");
    assert!(rules.contains("css-display-none"), "{rules}");
    assert!(
        !rules.contains("walls") && !rules.contains("off"),
        "{rules}"
    );
}

#[test]
fn new_personas_get_their_own_storage_and_colour() {
    let pack = include_str!("../../../packs/identity/characters.json");
    let first = new_persona(pack.into(), Some("Work".into()), false, vec![]).unwrap();
    assert_eq!((first.id.as_str(), first.label.as_str()), ("tabs", "Work"));
    assert_eq!(first.seed.len(), 32);
    let burner = new_persona(pack.into(), None, true, vec![first.clone()]).unwrap();
    assert!(burner.burner);
    assert_ne!(burner.id, first.id);
    assert_ne!(burner.colour, first.colour);
    assert!(!burner.label.is_empty());
    persona_storage_name(burner.id.clone()).unwrap();

    let mut damaged = first.clone();
    damaged.id = "../escape".into();
    let refused = new_persona(pack.into(), None, false, vec![damaged]);
    assert!(matches!(refused, Err(RenegadeError::Invalid(_))));
    let refused = new_persona("{}".into(), None, false, vec![]);
    assert!(matches!(refused, Err(RenegadeError::Invalid(_))));
}

/// The app's keystore, in memory.
#[derive(Default)]
struct MemoryKeystore(Mutex<HashMap<String, Vec<u8>>>);

impl Keystore for MemoryKeystore {
    fn read(&self, name: String) -> Result<Option<Vec<u8>>, RenegadeError> {
        Ok(lock(&self.0).get(&name).cloned())
    }
    fn write(&self, name: String, secret: Vec<u8>) -> Result<(), RenegadeError> {
        lock(&self.0).insert(name, secret);
        Ok(())
    }
}

#[test]
fn the_vault_unlocks_with_its_master_password_and_finds_a_sites_logins() {
    let dir = scratch("vault");
    let path = text(&dir.join("vault.db"));
    let keystore: Arc<dyn Keystore> = Arc::new(MemoryKeystore::default());
    let vault = Vault::open(path.clone(), keystore.clone()).unwrap();
    assert!(!vault.has_master_password() && !vault.is_locked());
    {
        let mut inner = lock(&vault.0);
        inner
            .set_master_password("", Some("correct horse"))
            .unwrap();
        let login = renegade_vault::Login {
            site: "example.org".into(),
            origin: "https://login.example.org".into(),
            username: "ada".into(),
            password: "s3cret".into(),
            persona: None,
            notes: String::new(),
        };
        inner.add(&login).unwrap();
    }
    vault.lock();
    assert!(vault.is_locked());
    assert!(matches!(
        vault.logins_for("example.org".into()),
        Err(RenegadeError::Locked)
    ));
    assert!(matches!(
        vault.unlock("wrong".into()),
        Err(RenegadeError::WrongPassword)
    ));
    vault.unlock("correct horse".into()).unwrap();
    let logins = vault.logins_for("example.org".into()).unwrap();
    assert_eq!(logins.len(), 1);
    assert_eq!(
        (logins[0].username.as_str(), logins[0].password.as_str()),
        ("ada", "s3cret")
    );
    assert!(vault.logins_for("example.com".into()).unwrap().is_empty());
    assert!(!format!("{:?}", logins[0]).contains("s3cret"));
    drop(vault);

    // Opened again, locked; another keystore cannot open it at all.
    let vault = Vault::open(path.clone(), keystore).unwrap();
    assert!(vault.is_locked());
    let empty: Arc<dyn Keystore> = Arc::new(MemoryKeystore::default());
    assert!(Vault::open(path, empty).is_err());
}

#[test]
fn the_vault_saves_a_sign_in_once_and_updates_a_changed_password() {
    let dir = scratch("vault-save");
    let keystore: Arc<dyn Keystore> = Arc::new(MemoryKeystore::default());
    let vault = Vault::open(text(&dir.join("vault.db")), keystore).unwrap();
    let site = site_of("https://accounts.example.co.uk/sign-in".into()).unwrap();
    assert_eq!(site, "example.co.uk");
    assert_eq!(site_of("about:blank".into()), None);

    let offer = |password: &str| {
        vault
            .offer(site.clone(), "ada".into(), password.into())
            .unwrap()
    };
    assert_eq!(offer("one"), VaultOffer::Save);
    let saved = VaultLogin {
        id: 0,
        site: site.clone(),
        origin: "https://accounts.example.co.uk".into(),
        username: "ada".into(),
        password: "one".into(),
        persona: Some("tabs".into()),
    };
    let id = vault.save(saved.clone(), None).unwrap();
    assert_eq!(offer("one"), VaultOffer::Known { id });
    assert_eq!(offer("two"), VaultOffer::Update { id });
    let changed = VaultLogin {
        password: "two".into(),
        ..saved
    };
    assert_eq!(vault.save(changed, Some(id)).unwrap(), id);
    let logins = vault.logins_for(site.clone()).unwrap();
    assert_eq!(logins.len(), 1);
    assert_eq!(logins[0].password, "two");
    vault.mark_used(id).unwrap();
}

#[test]
fn the_vault_hears_only_bounded_agent_messages() {
    let heard = hear_vault(r#"{"t":"vault.submit","username":"ada","password":"pw"}"#.into());
    assert_eq!(
        heard,
        Some(VaultHeard::Submitted {
            username: "ada".into(),
            password: "pw".into()
        })
    );
    // No password, a password too long, or not the vault's: nothing.
    assert_eq!(
        hear_vault(r#"{"t":"vault.submit","username":"ada","password":""}"#.into()),
        None
    );
    let long = format!(
        r#"{{"t":"vault.submit","username":"ada","password":"{}"}}"#,
        "x".repeat(2000)
    );
    assert_eq!(hear_vault(long), None);
    assert_eq!(hear_vault(r#"{"url":"https://example.org/"}"#.into()), None);
    let focus =
        r#"{"t":"vault.focus","x":1,"y":2,"width":3,"height":4,"new":false,"contact":false}"#;
    assert_eq!(
        hear_vault(focus.into()),
        Some(VaultHeard::Focus {
            new: false,
            contact: false
        })
    );
    // Its Debug never shows a password.
    let shown = format!(
        "{:?}",
        hear_vault(r#"{"t":"vault.submit","username":"a","password":"secret"}"#.into())
    );
    assert!(!shown.contains("secret"));
}

#[test]
fn the_address_bar_ranks_what_was_visited_and_keeps_it() {
    let dir = scratch("nav");
    let path = text(&dir.join("renegade.db"));
    let destinations = include_str!("../../../packs/destinations/destinations.json");
    let bar = AddressBar::open(path.clone(), destinations.into()).unwrap();
    assert!(bar.suggest("exa".into(), 5).rows.is_empty());
    for tab in 1..=2 {
        bar.navigated(
            tab,
            "https://example.org/".into(),
            "tabs".into(),
            VisitKind::Chosen,
            true,
        );
        bar.titled(tab, "Example".into());
        bar.closed(tab);
    }
    let list = bar.suggest("exa".into(), 5);
    assert_eq!(list.rows[0].url, "https://example.org/");
    assert_eq!(list.rows[0].title, "Example");
    bar.save().unwrap();
    drop(bar);

    let bar = AddressBar::open(path, destinations.into()).unwrap();
    let list = bar.suggest("exa".into(), 5);
    assert_eq!(list.rows[0].url, "https://example.org/");
    assert!(AddressBar::open(text(&dir.join("x.db")), "nope".into()).is_err());
}
