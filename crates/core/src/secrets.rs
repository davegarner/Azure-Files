//! Secrets (account keys, connection strings, Entra refresh tokens) in the OS
//! credential store: Windows Credential Manager / macOS Keychain.
//!
//! Windows limits a credential blob to 2560 bytes stored as UTF-16 (~1280
//! chars); refresh tokens can exceed that, so values are split into chunks:
//! entry `<key>` holds the chunk count, entries `<key>#0..n` hold the data.

use std::sync::Arc;

use keyring_core::{Entry, Error as KeyringError};

const SERVICE: &str = "AzureBlobClient";
const CHUNK_CHARS: usize = 1000;

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("credential store error: {0}")]
    Store(#[from] KeyringError),
    #[error("stored secret is corrupt: {0}")]
    Corrupt(String),
    #[error("no OS credential store on this platform")]
    Unsupported,
}

/// Which secret of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    ConnectionString,
    RefreshToken,
    /// S3 access key id and secret access key, as JSON.
    S3Credentials,
    /// Address of an unfinished upload (stored under the transfer's own key,
    /// not an account's).
    UploadSession,
}

impl SecretKind {
    fn as_str(self) -> &'static str {
        match self {
            SecretKind::ConnectionString => "connection-string",
            SecretKind::RefreshToken => "refresh-token",
            SecretKind::S3Credentials => "s3-credentials",
            SecretKind::UploadSession => "upload-session",
        }
    }
}

/// Install the platform credential store as keyring-core's default.
/// Call once at startup, before any other function in this module.
pub fn init_platform_store() -> Result<(), SecretError> {
    #[cfg(target_os = "windows")]
    {
        let store: Arc<keyring_core::CredentialStore> = windows_native_keyring_store::Store::new()?;
        keyring_core::set_default_store(store);
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let store: Arc<keyring_core::CredentialStore> = apple_native_keyring_store::keychain::Store::new()?;
        keyring_core::set_default_store(store);
        Ok(())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = Arc::<()>::new(());
        Err(SecretError::Unsupported)
    }
}

fn key(account_id: &str, kind: SecretKind) -> String {
    format!("{account_id}:{}", kind.as_str())
}

fn entry(user: &str) -> Result<Entry, SecretError> {
    Ok(Entry::new(SERVICE, user)?)
}

fn delete_if_present(user: &str) -> Result<(), SecretError> {
    match entry(user)?.delete_credential() {
        Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub fn set(account_id: &str, kind: SecretKind, value: &str) -> Result<(), SecretError> {
    delete(account_id, kind)?; // drop stale chunks if the new value is shorter
    let base = key(account_id, kind);
    let chars: Vec<char> = value.chars().collect();
    let chunks: Vec<String> = chars.chunks(CHUNK_CHARS).map(|c| c.iter().collect()).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        entry(&format!("{base}#{i}"))?.set_password(chunk)?;
    }
    // Count written last: a crash mid-write leaves no readable (partial) secret.
    entry(&base)?.set_password(&chunks.len().to_string())?;
    Ok(())
}

/// `Ok(None)` when no secret is stored.
pub fn get(account_id: &str, kind: SecretKind) -> Result<Option<String>, SecretError> {
    let base = key(account_id, kind);
    let count = match entry(&base)?.get_password() {
        Ok(c) => c,
        Err(KeyringError::NoEntry) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let n: usize = count.parse().map_err(|_| SecretError::Corrupt(format!("{base}: bad chunk count")))?;
    let mut out = String::new();
    for i in 0..n {
        match entry(&format!("{base}#{i}"))?.get_password() {
            Ok(part) => out.push_str(&part),
            Err(KeyringError::NoEntry) => return Err(SecretError::Corrupt(format!("{base}: chunk {i} missing"))),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(Some(out))
}

pub fn delete(account_id: &str, kind: SecretKind) -> Result<(), SecretError> {
    let base = key(account_id, kind);
    let count = match entry(&base)?.get_password() {
        Ok(c) => c.parse::<usize>().unwrap_or(0),
        Err(KeyringError::NoEntry) => 0,
        Err(e) => return Err(e.into()),
    };
    delete_if_present(&base)?;
    for i in 0..count {
        delete_if_present(&format!("{base}#{i}"))?;
    }
    Ok(())
}

/// Remove every secret belonging to an account.
pub fn delete_all(account_id: &str) -> Result<(), SecretError> {
    delete(account_id, SecretKind::ConnectionString)?;
    delete(account_id, SecretKind::RefreshToken)?;
    delete(account_id, SecretKind::S3Credentials)
}

#[cfg(test)]
pub(crate) fn use_mock_store() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let store: Arc<keyring_core::CredentialStore> = keyring_core::mock::Store::new().expect("mock store");
        keyring_core::set_default_store(store);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_short_and_missing() {
        use_mock_store();
        assert_eq!(get("t1", SecretKind::ConnectionString).unwrap(), None);
        set("t1", SecretKind::ConnectionString, "AccountName=a;AccountKey=k").unwrap();
        assert_eq!(get("t1", SecretKind::ConnectionString).unwrap().as_deref(), Some("AccountName=a;AccountKey=k"));
        // Kinds are independent.
        assert_eq!(get("t1", SecretKind::RefreshToken).unwrap(), None);
    }

    #[test]
    fn long_values_are_chunked_and_shrinking_cleans_up() {
        use_mock_store();
        let long: String = (0..3500).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
        set("t2", SecretKind::RefreshToken, &long).unwrap();
        assert_eq!(get("t2", SecretKind::RefreshToken).unwrap().as_deref(), Some(long.as_str()));
        assert!(Entry::new(SERVICE, "t2:refresh-token#3").unwrap().get_password().is_ok());

        set("t2", SecretKind::RefreshToken, "short").unwrap();
        assert_eq!(get("t2", SecretKind::RefreshToken).unwrap().as_deref(), Some("short"));
        assert!(matches!(
            Entry::new(SERVICE, "t2:refresh-token#3").unwrap().get_password(),
            Err(KeyringError::NoEntry)
        ));
    }

    #[test]
    fn delete_all_removes_everything() {
        use_mock_store();
        set("t3", SecretKind::ConnectionString, "x").unwrap();
        set("t3", SecretKind::RefreshToken, &"y".repeat(2500)).unwrap();
        delete_all("t3").unwrap();
        assert_eq!(get("t3", SecretKind::ConnectionString).unwrap(), None);
        assert_eq!(get("t3", SecretKind::RefreshToken).unwrap(), None);
        delete_all("t3").unwrap(); // idempotent
    }
}
