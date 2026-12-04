use super::*;
use std::path::PathBuf;

/// A folder of its own for one test's `vault.db`, removed afterwards.
struct Dir(PathBuf);

impl Dir {
    fn new(test: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("renegade-vault-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn db(&self) -> PathBuf {
        self.0.join("vault.db")
    }
    /// Everything on disk: the database and its write-ahead log.
    fn bytes(&self) -> Vec<u8> {
        std::fs::read_dir(&self.0)
            .unwrap()
            .flat_map(|entry| std::fs::read(entry.unwrap().path()).unwrap())
            .collect()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn login(site: &str, username: &str, password: &str) -> Login {
    Login {
        site: site.into(),
        origin: format!("https://accounts.{site}"),
        username: username.into(),
        password: password.into(),
        persona: Some("tabs".into()),
        notes: String::new(),
    }
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}

#[test]
fn a_saved_login_comes_back_and_the_file_holds_no_site_or_username() {
    let dir = Dir::new("roundtrip");
    let keystore = MemoryKeystore::default();
    let saved = login("fixture-site.test", "renegade-user", "correct horse");
    {
        let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
        vault.add(&saved).unwrap();
        vault
            .add(&login("other-site.test", "someone", "else"))
            .unwrap();
    }
    let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
    let found = vault.logins_for("fixture-site.test").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].login, saved);
    assert_eq!(vault.logins().unwrap().len(), 2);
    assert!(vault.logins_for("nowhere.test").unwrap().is_empty());
    drop(vault);

    let bytes = dir.bytes();
    assert!(!bytes.is_empty());
    for clear in [
        "fixture-site",
        "renegade-user",
        "correct horse",
        "accounts.",
    ] {
        assert!(!contains(&bytes, clear), "{clear} is in the file");
    }
}

#[test]
fn update_delete_and_last_used() {
    let dir = Dir::new("update");
    let keystore = MemoryKeystore::default();
    let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
    let id = vault.add(&login("a.test", "me", "old")).unwrap();
    vault.update(id, &login("a.test", "me", "new")).unwrap();
    vault.mark_used(id).unwrap();
    let item = &vault.logins_for("a.test").unwrap()[0];
    assert_eq!(item.login.password, "new");
    assert!(item.last_used.is_some());
    assert!(matches!(
        vault.update(id + 1, &login("a.test", "me", "x")),
        Err(Error::NoItem(_))
    ));
    vault.delete(id).unwrap();
    assert!(vault.logins().unwrap().is_empty());
}

#[test]
fn the_vault_does_not_open_without_its_keystore_entry() {
    let dir = Dir::new("keystore");
    let keystore = MemoryKeystore::default();
    drop(Vault::open(&dir.db(), &keystore).unwrap());

    keystore.clear();
    assert!(matches!(
        Vault::open(&dir.db(), &keystore),
        Err(Error::NoKeystoreEntry)
    ));

    // Another vault's entry under this vault's name.
    let id: Vec<u8> = Connection::open(dir.db())
        .unwrap()
        .query_row("SELECT value FROM meta WHERE key = 'id'", [], |r| r.get(0))
        .unwrap();
    let name = keystore_name(&id.try_into().unwrap());
    keystore.write(&name, &[7; 32]).unwrap();
    assert!(matches!(
        Vault::open(&dir.db(), &keystore),
        Err(Error::WrongKeystoreEntry)
    ));
    keystore.write(&name, &[7; 5]).unwrap();
    assert!(matches!(
        Vault::open(&dir.db(), &keystore),
        Err(Error::WrongKeystoreEntry)
    ));
}

#[test]
fn a_master_password_locks_the_vault_until_given() {
    let dir = Dir::new("master");
    let keystore = MemoryKeystore::default();
    {
        let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
        vault.add(&login("a.test", "me", "secret")).unwrap();
        vault
            .set_master_password("", Some("hunter2 but longer"))
            .unwrap();
        assert!(vault.has_master_password());
        assert!(!vault.is_locked());
        assert!(vault.check_password("hunter2 but longer").unwrap());
        assert!(!vault.check_password("hunter2").unwrap());
        vault.lock();
        assert!(matches!(vault.logins(), Err(Error::Locked)));
    }

    let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
    assert!(vault.is_locked());
    assert!(matches!(vault.logins(), Err(Error::Locked)));
    assert!(matches!(vault.unlock("wrong"), Err(Error::WrongPassword)));
    vault.unlock("hunter2 but longer").unwrap();
    assert_eq!(vault.logins().unwrap()[0].login.password, "secret");

    // Changing needs the current one.
    assert!(matches!(
        vault.set_master_password("wrong", None),
        Err(Error::WrongPassword)
    ));
    vault
        .set_master_password("hunter2 but longer", None)
        .unwrap();
    drop(vault);
    let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
    assert!(!vault.has_master_password());
    assert!(!vault.is_locked());
    assert_eq!(vault.logins().unwrap().len(), 1);

    // The password alone does not open it either.
    vault.set_master_password("", Some("pw")).unwrap();
    drop(vault);
    keystore.clear();
    assert!(matches!(
        Vault::open(&dir.db(), &keystore),
        Err(Error::NoKeystoreEntry)
    ));
}

#[test]
fn auto_lock_applies_only_with_a_master_password() {
    let dir = Dir::new("autolock");
    let keystore = MemoryKeystore::default();
    let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
    vault.set_auto_lock(Duration::ZERO);
    vault.lock();
    assert!(!vault.is_locked());
    assert!(vault.logins().is_ok());

    vault.set_master_password("", Some("pw")).unwrap();
    assert!(vault.is_locked());
    assert!(matches!(
        vault.add(&login("a.test", "u", "p")),
        Err(Error::Locked)
    ));
    vault.set_auto_lock(DEFAULT_AUTO_LOCK);
    vault.unlock("pw").unwrap();
    assert!(vault.add(&login("a.test", "u", "p")).is_ok());
}

#[test]
fn records_moved_between_rows_or_altered_do_not_open() {
    let dir = Dir::new("tamper");
    let keystore = MemoryKeystore::default();
    let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
    let a = vault.add(&login("a.test", "alice", "1")).unwrap();
    let b = vault.add(&login("a.test", "bob", "2")).unwrap();
    // Bob's record under Alice's id.
    vault
        .db
        .execute(
            "UPDATE item SET blob = (SELECT blob FROM item WHERE id = ?2) WHERE id = ?1",
            [a, b],
        )
        .unwrap();
    assert!(matches!(vault.logins(), Err(Error::Damaged(_))));
    vault
        .db
        .execute("UPDATE item SET blob = x'00' WHERE id = ?1", [a])
        .unwrap();
    assert!(matches!(vault.logins(), Err(Error::Damaged(_))));
}

#[test]
fn a_kdf_cost_out_of_range_is_refused() {
    let dir = Dir::new("kdf");
    let keystore = MemoryKeystore::default();
    let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
    vault.set_master_password("", Some("pw")).unwrap();
    let huge = Kdf {
        memory: u32::MAX,
        passes: 3,
        salt: [0; 16],
    };
    vault
        .db
        .execute(
            "UPDATE meta SET value = ?1 WHERE key = 'kdf'",
            [huge.to_bytes()],
        )
        .unwrap();
    drop(vault);
    assert!(matches!(
        Vault::open(&dir.db(), &keystore),
        Err(Error::Damaged(_))
    ));
}

fn home() -> Identity {
    let mut home = Identity::default();
    home.label = "Home".into();
    home.given_name = "Ada".into();
    home.family_name = "Example".into();
    home.email = "ada@example.test".into();
    home.street = "1 Fixture Lane".into();
    home.city = "Testville".into();
    home
}

#[test]
fn identities_are_kept_encrypted_apart_from_logins() {
    let dir = Dir::new("identities");
    let keystore = MemoryKeystore::default();
    {
        let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
        vault.add(&login("a.test", "me", "pw")).unwrap();
        let id = vault.add_identity(&home()).unwrap();
        assert_eq!(vault.identities().unwrap(), [(id, home())]);
        assert_eq!(vault.logins().unwrap().len(), 1);
        // An identity's record moved to a login's row does not open as a login.
        vault
            .db
            .execute(
                "UPDATE item SET blob = (SELECT blob FROM item WHERE id = ?1), kind = 'login' WHERE kind = 'login'",
                [id],
            )
            .unwrap();
        assert!(matches!(vault.logins(), Err(Error::Damaged(_))));
    }
    for clear in ["Fixture Lane", "Testville", "ada@example"] {
        assert!(!contains(&dir.bytes(), clear), "{clear} is in the file");
    }
}

#[test]
fn identities_are_checked() {
    let mut padded = home();
    padded.city = "  Testville ".into();
    assert_eq!(padded.checked().unwrap().city, "Testville");
    let mut no_label = home();
    no_label.label = " ".into();
    assert!(no_label.checked().is_none());
    let mut label_only = Identity::default();
    label_only.label = "Empty".into();
    assert!(label_only.checked().is_none());
    let mut long = home();
    long.street = "x".repeat(257);
    assert!(long.checked().is_none());
    let mut control = home();
    control.phone = "1\n2".into();
    assert!(control.checked().is_none());
    assert!(!format!("{:?}", home()).contains("Ada"));
}

#[test]
fn debug_leaves_secrets_out() {
    let text = format!("{:?}", login("a.test", "renegade-user", "correct horse"));
    assert!(!text.contains("renegade-user") && !text.contains("correct horse"));
}

#[test]
fn a_sign_in_is_offered_for_saving_updating_or_nothing() {
    let dir = Dir::new("offer");
    let keystore = MemoryKeystore::default();
    let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
    assert_eq!(vault.offer("a.test", "me", "pw").unwrap(), Offer::Save);
    let id = vault.add(&login("a.test", "me", "pw")).unwrap();
    assert_eq!(vault.offer("a.test", "me", "pw").unwrap(), Offer::Known(id));
    assert_eq!(
        vault.offer("a.test", "me", "new").unwrap(),
        Offer::Update(id)
    );
    assert_eq!(vault.offer("a.test", "you", "pw").unwrap(), Offer::Save);
    assert_eq!(vault.offer("b.test", "me", "pw").unwrap(), Offer::Save);
}

#[test]
fn look_alikes_are_one_edit_away() {
    for (site, saved) in [
        ("examp1e.com", "example.com"),
        ("exampe.com", "example.com"),
        ("exxample.com", "example.com"),
        ("example.co", "example.com"),
        ("xample.com", "example.com"),
        ("exmaple.com", "example.com"),
    ] {
        assert!(looks_like(site, saved), "{site}");
    }
    for (site, saved) in [
        ("example.com", "example.com"),
        ("other.com", "example.com"),
        ("exmalpe.com", "example.com"),
        ("ab.com", "abcd.com"),
    ] {
        assert!(!looks_like(site, saved), "{site}");
    }
}

#[test]
fn sites_are_listed_once() {
    let dir = Dir::new("sites");
    let keystore = MemoryKeystore::default();
    let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
    vault.add(&login("b.test", "1", "x")).unwrap();
    vault.add(&login("a.test", "1", "x")).unwrap();
    vault.add(&login("b.test", "2", "x")).unwrap();
    assert_eq!(vault.sites().unwrap(), ["a.test", "b.test"]);
}

#[test]
fn a_chrome_export_imports_deduplicated_and_exports_behind_the_master_password() {
    let dir = Dir::new("import");
    let keystore = MemoryKeystore::default();
    let mut vault = Vault::open(&dir.db(), &keystore).unwrap();
    let path = format!(
        "{}/../../tests/fixtures/vault/chrome.csv",
        env!("CARGO_MANIFEST_DIR")
    );
    let read = transfer::read_csv(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(read.len(), 4);
    // The app makes logins of them with the registrable domain; the host stands in here.
    let logins: Vec<Login> = (read.iter())
        .map(|r| {
            let host = r.url.split('/').nth(2).unwrap().to_owned();
            let mut login = login(&host, &r.username, &r.password);
            login.origin = r.url.clone();
            login
        })
        .collect();
    assert_eq!(vault.import(&logins).unwrap(), (3, 1));
    assert_eq!(vault.import(&logins).unwrap(), (0, 4));
    assert_eq!(vault.logins().unwrap().len(), 3);

    assert_eq!(vault.export("").unwrap().len(), 3);
    vault.set_master_password("", Some("master pw")).unwrap();
    assert!(matches!(vault.export("wrong"), Err(Error::WrongPassword)));
    assert_eq!(vault.export("master pw").unwrap().len(), 3);
}
