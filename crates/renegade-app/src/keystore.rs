//! The vault's key in Windows Credential Manager (D60): a generic credential of the signed-in
//! user, which Windows keeps encrypted with DPAPI and opens with the user's login.

use renegade_vault::Keystore;
use windows_sys::Win32::{
    Foundation::{ERROR_NOT_FOUND, GetLastError},
    Security::Credentials::{
        CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW,
        CredFree, CredReadW, CredWriteW,
    },
};
use zeroize::Zeroizing;

pub struct CredentialManager;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

impl Keystore for CredentialManager {
    fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
        let name = wide(name);
        let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the call; on success
        // Windows hands back a credential that is ours until `CredFree`.
        let found = unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) };
        if found == 0 {
            // SAFETY: reads the calling thread's last error, nothing else.
            let error = unsafe { GetLastError() };
            return match error {
                ERROR_NOT_FOUND => Ok(None),
                _ => Err(format!("CredReadW failed ({error})")),
            };
        }
        // SAFETY: `credential` is valid until `CredFree`, and its blob is `CredentialBlobSize`
        // bytes (none when the pointer is null).
        let secret = unsafe {
            let c = &*credential;
            let blob = match c.CredentialBlob.is_null() {
                true => &[][..],
                false => {
                    std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize)
                }
            };
            let secret = Zeroizing::new(blob.to_vec());
            // Windows' copy too: CredFree does not clear it.
            if !c.CredentialBlob.is_null() {
                std::ptr::write_bytes(c.CredentialBlob, 0, blob.len());
            }
            CredFree(credential.cast());
            secret
        };
        Ok(Some(secret))
    }

    fn write(&self, name: &str, secret: &[u8]) -> Result<(), String> {
        if secret.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err("secret too long".into());
        }
        let mut name = wide(name);
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: name.as_mut_ptr(),
            CredentialBlobSize: secret.len() as u32,
            // Windows only reads it.
            CredentialBlob: secret.as_ptr().cast_mut(),
            // This computer only: never roams with a domain profile.
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: every pointer in `credential` points into `name` or `secret`, which outlive
        // the call.
        if unsafe { CredWriteW(&credential, 0) } == 0 {
            // SAFETY: as above.
            return Err(format!("CredWriteW failed ({})", unsafe { GetLastError() }));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::Credentials::CredDeleteW;

    /// Writes, reads and deletes a throwaway entry in the user's real Credential Manager.
    #[test]
    fn a_secret_goes_into_credential_manager_and_comes_back() {
        let name = format!("Renegade vault test {}", std::process::id());
        let store = CredentialManager;
        assert!(store.read(&name).unwrap().is_none());
        store.write(&name, &[1, 2, 3, 0, 255]).unwrap();
        let read = store.read(&name).unwrap().unwrap();
        // SAFETY: a NUL-terminated name that outlives the call.
        unsafe { CredDeleteW(wide(&name).as_ptr(), CRED_TYPE_GENERIC, 0) };
        assert_eq!(&read[..], &[1, 2, 3, 0, 255]);
        assert!(store.read(&name).unwrap().is_none());
    }
}
