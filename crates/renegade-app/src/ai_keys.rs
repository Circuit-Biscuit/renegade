//! The cloud AI provider's API key, in the OS keystore as the vault's key is (Windows
//! Credential Manager, D60, D79): never in the database, the logs or an export.

use renegade_vault::Keystore;
use zeroize::Zeroizing;

// ponytail: one entry per provider for the Windows user, shared by their profiles; a profile's
// own id in the name if two profiles need different keys for one provider.
fn name(provider: &str) -> String {
    format!("Renegade AI key {provider}")
}

/// Keeps `key` for `provider`. The key goes into a request header, so it must be one line of
/// printable ASCII.
pub fn save_key(keystore: &dyn Keystore, provider: &str, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() || key.len() > 1024 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("not an API key".into());
    }
    keystore.write(&name(provider), key.as_bytes())
}

/// The key kept for `provider`, if any.
pub fn key(keystore: &dyn Keystore, provider: &str) -> Result<Option<Zeroizing<String>>, String> {
    let Some(secret) = keystore.read(&name(provider))? else {
        return Ok(None);
    };
    match std::str::from_utf8(&secret) {
        Ok("") => Ok(None),
        Ok(key) => Ok(Some(Zeroizing::new(key.to_owned()))),
        Err(_) => Err("the kept key is not text".into()),
    }
}

/// Forgets the key for `provider`.
// ponytail: an empty entry, since the keystore has no delete; `CredDeleteW` if an empty entry
// left in Credential Manager bothers anyone.
pub fn forget_key(keystore: &dyn Keystore, provider: &str) -> Result<(), String> {
    keystore.write(&name(provider), b"")
}

#[cfg(test)]
mod tests {
    use super::*;
    use renegade_vault::MemoryKeystore;

    #[test]
    fn a_key_is_kept_read_and_forgotten() {
        let keystore = MemoryKeystore::default();
        assert_eq!(key(&keystore, "openai").unwrap(), None);
        save_key(&keystore, "openai", "  sk-test-123  ").unwrap();
        assert_eq!(
            key(&keystore, "openai").unwrap().unwrap().as_str(),
            "sk-test-123"
        );
        assert_eq!(key(&keystore, "mistral").unwrap(), None);
        forget_key(&keystore, "openai").unwrap();
        assert_eq!(key(&keystore, "openai").unwrap(), None);
    }

    #[test]
    fn a_key_that_could_break_a_header_is_refused() {
        let keystore = MemoryKeystore::default();
        for bad in ["", "sk-1\r\nX-Evil: 1", "sk 1", "ключ"] {
            assert!(save_key(&keystore, "openai", bad).is_err(), "{bad:?}");
        }
    }
}
