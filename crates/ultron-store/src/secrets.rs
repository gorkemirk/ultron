//! Secret storage: Windows Credential Manager for API keys, DPAPI-encrypted files for OAuth
//! token bundles, and an isolated file-backed test mode when `ULTRON_DATA_DIR` is overridden or
//! constructed with [`SecretStore::in_dir_dpapi`].
//!
//! Secrets never implement plain `Debug`, never get logged, and never leave Rust.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use ultron_core::models::ProviderId;
use windows::Win32::Foundation::LocalFree;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

const CRED_PREFIX: &str = "Ultron/api-key/";

#[derive(Debug, Error)]
pub enum SecretError {
    #[error("could not access Windows Credential Manager: {0}")]
    CredentialManager(String),
    #[error("could not protect or unprotect secret with DPAPI: {0}")]
    Dpapi(String),
    #[error("I/O error in secret vault: {0}")]
    Io(#[from] std::io::Error),
    #[error("corrupt secret payload: {0}")]
    Serde(#[from] serde_json::Error),
}

/// A secret string that redacts itself in `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Masked label safe to show in the UI (e.g. `...7f2a`).
    pub fn masked_suffix(&self) -> String {
        let chars: Vec<char> = self.0.chars().collect();
        if chars.len() <= 4 {
            "••••".to_owned()
        } else {
            let tail: String = chars[chars.len() - 4..].iter().collect();
            format!("•••{tail}")
        }
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString([REDACTED])")
    }
}

/// Stored OAuth token bundle (ChatGPT subscription sign-in, etc.).
#[derive(Clone, Serialize, Deserialize)]
pub struct OAuthBundle {
    pub access_token: SecretString,
    pub refresh_token: Option<SecretString>,
    /// Identifies the account at the next sign-in.
    #[serde(default)]
    pub id_token: Option<SecretString>,
    pub expires_at_ms: i64,
    pub account_label: Option<String>,
    pub client_id: Option<String>,
}

impl fmt::Debug for OAuthBundle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthBundle")
            .field("expires_at_ms", &self.expires_at_ms)
            .field("account_label", &self.account_label)
            .finish_non_exhaustive()
    }
}

/// What stays after signing out: who this installation is at the provider. Not a secret by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthRegistration {
    pub host_id: String,
    pub client_id: Option<String>,
}

/// Stores API keys and OAuth bundles securely on Windows.
#[derive(Clone)]
pub struct SecretStore {
    vault_dir: PathBuf,
    /// When true, API keys are stored via Windows Credential Manager; when false (isolated test
    /// directories), they are stored in DPAPI-encrypted files under `vault_dir` so tests never
    /// touch the user's real Credential Manager.
    use_credential_manager: bool,
}

impl SecretStore {
    /// Production store: Windows Credential Manager for API keys + DPAPI files in `data_dir/vault`.
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            vault_dir: data_dir.join("vault"),
            use_credential_manager: std::env::var_os("ULTRON_DATA_DIR").is_none(),
        }
    }

    /// Isolated store using DPAPI files inside `dir` (for tests).
    pub fn in_dir_dpapi(dir: PathBuf) -> Self {
        Self {
            vault_dir: dir.join("vault"),
            use_credential_manager: false,
        }
    }

    pub fn set_api_key(&self, provider: ProviderId, key: &str) -> Result<(), SecretError> {
        let trimmed = key.trim();
        if self.use_credential_manager {
            cred_write(&cred_target(provider), trimmed.as_bytes())
        } else {
            self.write_dpapi_file(
                &format!("apikey-{}.dpapi", provider.as_str()),
                trimmed.as_bytes(),
            )
        }
    }

    pub fn get_api_key(&self, provider: ProviderId) -> Result<Option<SecretString>, SecretError> {
        let bytes = if self.use_credential_manager {
            cred_read(&cred_target(provider))?
        } else {
            self.read_dpapi_file(&format!("apikey-{}.dpapi", provider.as_str()))?
        };
        Ok(bytes
            .and_then(|b| String::from_utf8(b).ok())
            .map(SecretString::new))
    }

    pub fn delete_api_key(&self, provider: ProviderId) -> Result<(), SecretError> {
        if self.use_credential_manager {
            cred_delete(&cred_target(provider))
        } else {
            self.delete_file(&format!("apikey-{}.dpapi", provider.as_str()))
        }
    }

    pub fn set_oauth(&self, name: &str, bundle: &OAuthBundle) -> Result<(), SecretError> {
        let json = serde_json::to_vec(bundle)?;
        self.write_dpapi_file(&format!("oauth-{name}.dpapi"), &json)
    }

    pub fn get_oauth(&self, name: &str) -> Result<Option<OAuthBundle>, SecretError> {
        let Some(bytes) = self.read_dpapi_file(&format!("oauth-{name}.dpapi"))? else {
            return Ok(None);
        };
        Ok(Some(serde_json::from_slice(&bytes)?))
    }

    pub fn set_registration(&self, name: &str, reg: &OAuthRegistration) -> Result<(), SecretError> {
        self.write_dpapi_file(
            &format!("oauth-{name}-client.dpapi"),
            &serde_json::to_vec(reg)?,
        )
    }

    /// The registration of this installation, created on first use.
    pub fn registration(&self, name: &str) -> Result<OAuthRegistration, SecretError> {
        if let Some(bytes) = self.read_dpapi_file(&format!("oauth-{name}-client.dpapi"))? {
            return Ok(serde_json::from_slice(&bytes)?);
        }
        let fresh = OAuthRegistration {
            host_id: format!("urn:uuid:{}", uuid::Uuid::new_v4()),
            client_id: None,
        };
        self.set_registration(name, &fresh)?;
        Ok(fresh)
    }

    pub fn delete_oauth(&self, name: &str) -> Result<(), SecretError> {
        self.delete_file(&format!("oauth-{name}.dpapi"))
    }

    fn write_dpapi_file(&self, filename: &str, plaintext: &[u8]) -> Result<(), SecretError> {
        fs::create_dir_all(&self.vault_dir)?;
        let encrypted = dpapi_protect(plaintext)?;
        let path = self.vault_dir.join(filename);
        atomic_write(&path, &encrypted)?;
        Ok(())
    }

    fn read_dpapi_file(&self, filename: &str) -> Result<Option<Vec<u8>>, SecretError> {
        let path = self.vault_dir.join(filename);
        let encrypted = match fs::read(&path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        Ok(Some(dpapi_unprotect(&encrypted)?))
    }

    fn delete_file(&self, filename: &str) -> Result<(), SecretError> {
        let path = self.vault_dir.join(filename);
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

fn cred_target(provider: ProviderId) -> String {
    format!("{CRED_PREFIX}{}", provider.as_str())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn cred_write(target: &str, secret: &[u8]) -> Result<(), SecretError> {
    let mut target_wide: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let mut user_wide: Vec<u16> = "ultron".encode_utf16().chain([0]).collect();
    let mut blob = secret.to_vec();

    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target_wide.as_mut_ptr()),
        CredentialBlobSize: u32::try_from(blob.len())
            .map_err(|_| SecretError::CredentialManager("secret too large".to_owned()))?,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user_wide.as_mut_ptr()),
        ..Default::default()
    };

    // SAFETY: `cred` points to stack-owned buffers alive for the duration of `CredWriteW`.
    unsafe { CredWriteW(&cred, 0) }.map_err(|e| SecretError::CredentialManager(e.to_string()))
}

fn cred_read(target: &str) -> Result<Option<Vec<u8>>, SecretError> {
    let target_h = HSTRING::from(target);
    let mut ptr: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `target_h` is valid null-terminated UTF-16; `ptr` receives an OS-allocated struct
    // freed below with `CredFree`.
    let res = unsafe { CredReadW(PCWSTR(target_h.as_ptr()), CRED_TYPE_GENERIC, None, &mut ptr) };
    if let Err(err) = res {
        // ERROR_NOT_FOUND = 1168 (0x80070490)
        if (err.code().0 as u32) == 0x8007_0490 {
            return Ok(None);
        }
        return Err(SecretError::CredentialManager(err.to_string()));
    }
    if ptr.is_null() {
        return Ok(None);
    }
    // SAFETY: `ptr` is non-null and valid until `CredFree`.
    let bytes = unsafe {
        let cred = &*ptr;
        let slice = if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
        };
        let owned = slice.to_vec();
        CredFree(ptr.cast());
        owned
    };
    Ok(Some(bytes))
}

fn cred_delete(target: &str) -> Result<(), SecretError> {
    let target_h = HSTRING::from(target);
    // SAFETY: `target_h` is valid null-terminated UTF-16.
    match unsafe { CredDeleteW(PCWSTR(target_h.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(()),
        Err(err) if (err.code().0 as u32) == 0x8007_0490 => Ok(()),
        Err(err) => Err(SecretError::CredentialManager(err.to_string())),
    }
}

pub fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>, SecretError> {
    let mut input_buf = plaintext.to_vec();
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(input_buf.len())
            .map_err(|_| SecretError::Dpapi("input too large".to_owned()))?,
        pbData: input_buf.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` points to valid bytes; `output` is allocated by Windows and freed with `LocalFree`.
    unsafe {
        CryptProtectData(
            &input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    }
    .map_err(|e| SecretError::Dpapi(e.to_string()))?;

    // SAFETY: `output.pbData` is valid for `output.cbData` bytes and freed via `LocalFree`.
    let protected = unsafe {
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let owned = slice.to_vec();
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            output.pbData.cast(),
        )));
        owned
    };
    Ok(protected)
}

pub fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>, SecretError> {
    let mut input_buf = ciphertext.to_vec();
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(input_buf.len())
            .map_err(|_| SecretError::Dpapi("input too large".to_owned()))?,
        pbData: input_buf.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` points to valid encrypted bytes; `output` is freed with `LocalFree`.
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    }
    .map_err(|e| SecretError::Dpapi(e.to_string()))?;

    // SAFETY: `output.pbData` is valid for `output.cbData` bytes and freed via `LocalFree`.
    let plain = unsafe {
        let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize);
        let owned = slice.to_vec();
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(
            output.pbData.cast(),
        )));
        owned
    };
    Ok(plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_string_redacts_in_debug_and_masks_suffix() {
        let s = SecretString::new("AIzaSyTEST1234567890");
        assert!(!format!("{s:?}").contains("AIza"));
        assert_eq!(s.masked_suffix(), "•••7890");
    }

    #[test]
    fn dpapi_store_round_trips_api_keys_and_oauth() {
        let dir = std::env::temp_dir().join(format!("ultron-sec-test-{}", uuid::Uuid::new_v4()));
        let store = SecretStore::in_dir_dpapi(dir.clone());

        assert_eq!(store.get_api_key(ProviderId::Gemini).unwrap(), None);
        store
            .set_api_key(ProviderId::Gemini, "AIza-fake-key-9999")
            .unwrap();
        let loaded = store.get_api_key(ProviderId::Gemini).unwrap().unwrap();
        assert_eq!(loaded.expose(), "AIza-fake-key-9999");

        let oauth = OAuthBundle {
            access_token: SecretString::new("tok-access"),
            refresh_token: Some(SecretString::new("tok-refresh")),
            id_token: None,
            expires_at_ms: 1_900_000_000_000,
            account_label: Some("user@example.com".to_owned()),
            client_id: Some("cid-1".to_owned()),
        };
        store.set_oauth("chatgpt", &oauth).unwrap();
        let got = store.get_oauth("chatgpt").unwrap().unwrap();
        assert_eq!(got.access_token.expose(), "tok-access");
        assert_eq!(got.account_label.as_deref(), Some("user@example.com"));

        let first = store.registration("chatgpt").unwrap();
        store.delete_oauth("chatgpt").unwrap();
        assert_eq!(store.registration("chatgpt").unwrap(), first);

        store.delete_api_key(ProviderId::Gemini).unwrap();
        assert_eq!(store.get_api_key(ProviderId::Gemini).unwrap(), None);
        let _ = fs::remove_dir_all(dir);
    }
}
