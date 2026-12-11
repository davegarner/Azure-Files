//! Configured storage accounts, persisted as JSON. Holds NO secrets: those
//! live in the OS credential store (see `secrets`), keyed by `Account::id`.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

const FILE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthConfig {
    /// Secret (connection string, account key form or SAS form) in keychain.
    ConnectionString,
    /// Entra ID sign-in; refresh token in keychain.
    Entra { tenant_id: String, client_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Stable random id; keychain key prefix.
    pub id: String,
    pub display_name: String,
    pub account_name: String,
    /// Blob endpoint, e.g. `https://acct.blob.core.windows.net/`.
    pub blob_endpoint: String,
    pub auth: AuthConfig,
}

#[derive(Debug, thiserror::Error)]
pub enum AccountStoreError {
    #[error("could not read or write account file {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("account file {path} is not valid: {source}")]
    Parse { path: PathBuf, source: serde_json::Error },
    #[error("account file {path} has unsupported version {version}")]
    Version { path: PathBuf, version: u32 },
    #[error("an account named '{0}' already exists")]
    DuplicateName(String),
    #[error("no account with id {0}")]
    NotFound(String),
}

#[derive(Serialize, Deserialize)]
struct FileFormat {
    version: u32,
    accounts: Vec<Account>,
}

pub struct AccountStore {
    path: PathBuf,
    accounts: Vec<Account>,
}

pub fn new_account_id() -> String {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("OS random number generator unavailable");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl AccountStore {
    /// Load from `path`; a missing file means no accounts yet.
    pub fn load(path: impl Into<PathBuf>) -> Result<Self, AccountStoreError> {
        let path = path.into();
        let accounts = match fs::read_to_string(&path) {
            Ok(text) => {
                let f: FileFormat = serde_json::from_str(&text)
                    .map_err(|source| AccountStoreError::Parse { path: path.clone(), source })?;
                if f.version != FILE_VERSION {
                    return Err(AccountStoreError::Version { path, version: f.version });
                }
                f.accounts
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(source) => return Err(AccountStoreError::Io { path, source }),
        };
        Ok(Self { path, accounts })
    }

    pub fn list(&self) -> &[Account] {
        &self.accounts
    }

    pub fn get(&self, id: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == id)
    }

    /// Add and persist. Display names must be unique (case-insensitive).
    pub fn add(&mut self, account: Account) -> Result<(), AccountStoreError> {
        if self.accounts.iter().any(|a| a.display_name.eq_ignore_ascii_case(&account.display_name)) {
            return Err(AccountStoreError::DuplicateName(account.display_name));
        }
        self.accounts.push(account);
        if let Err(e) = self.save() {
            self.accounts.pop(); // keep memory consistent with disk
            return Err(e);
        }
        Ok(())
    }

    /// Remove and persist; returns the removed account.
    pub fn remove(&mut self, id: &str) -> Result<Account, AccountStoreError> {
        let idx = self
            .accounts
            .iter()
            .position(|a| a.id == id)
            .ok_or_else(|| AccountStoreError::NotFound(id.to_string()))?;
        let removed = self.accounts.remove(idx);
        if let Err(e) = self.save() {
            self.accounts.insert(idx, removed);
            return Err(e);
        }
        Ok(removed)
    }

    /// Atomic write: temp file in the same directory, then rename.
    fn save(&self) -> Result<(), AccountStoreError> {
        let io_err = |source| AccountStoreError::Io { path: self.path.clone(), source };
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(io_err)?;
        }
        let json = serde_json::to_string_pretty(&FileFormat { version: FILE_VERSION, accounts: self.accounts.clone() })
            .expect("account list serializes");
        let tmp = tmp_path(&self.path);
        {
            let mut f = fs::File::create(&tmp).map_err(io_err)?;
            f.write_all(json.as_bytes()).map_err(io_err)?;
            f.sync_all().map_err(io_err)?;
        }
        fs::rename(&tmp, &self.path).map_err(io_err)
    }
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(".tmp");
    PathBuf::from(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("abc-test-{}-{}", name, new_account_id()));
        dir.join("accounts.json")
    }

    fn acct(name: &str, auth: AuthConfig) -> Account {
        Account {
            id: new_account_id(),
            display_name: name.into(),
            account_name: "acct".into(),
            blob_endpoint: "https://acct.blob.core.windows.net/".into(),
            auth,
        }
    }

    #[test]
    fn missing_file_is_empty_then_roundtrips() {
        let path = temp_file("roundtrip");
        let mut s = AccountStore::load(&path).unwrap();
        assert!(s.list().is_empty());

        let a = acct("Prod", AuthConfig::ConnectionString);
        let b = acct("Dev", AuthConfig::Entra { tenant_id: "t".into(), client_id: "c".into() });
        s.add(a.clone()).unwrap();
        s.add(b.clone()).unwrap();

        let reloaded = AccountStore::load(&path).unwrap();
        assert_eq!(reloaded.list(), &[a.clone(), b.clone()]);
        assert_eq!(reloaded.get(&b.id), Some(&b));
        assert!(!tmp_path(&path).exists());

        let mut s = reloaded;
        assert_eq!(s.remove(&a.id).unwrap(), a);
        assert_eq!(AccountStore::load(&path).unwrap().list(), &[b]);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn json_has_no_secret_fields_and_tagged_auth() {
        let path = temp_file("json");
        let mut s = AccountStore::load(&path).unwrap();
        s.add(acct("E", AuthConfig::Entra { tenant_id: "tid".into(), client_id: "cid".into() })).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"type\": \"entra\""), "{text}");
        assert!(text.contains("\"version\": 1"));
        for forbidden in ["key", "token", "secret", "password"] {
            assert!(!text.to_lowercase().contains(forbidden), "found '{forbidden}' in {text}");
        }
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn duplicate_names_and_missing_ids_rejected() {
        let path = temp_file("dup");
        let mut s = AccountStore::load(&path).unwrap();
        s.add(acct("Prod", AuthConfig::ConnectionString)).unwrap();
        assert!(matches!(s.add(acct("prod", AuthConfig::ConnectionString)), Err(AccountStoreError::DuplicateName(_))));
        assert_eq!(s.list().len(), 1);
        assert!(matches!(s.remove("nope"), Err(AccountStoreError::NotFound(_))));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn corrupt_and_future_files_error() {
        let path = temp_file("corrupt");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{not json").unwrap();
        assert!(matches!(AccountStore::load(&path), Err(AccountStoreError::Parse { .. })));
        fs::write(&path, r#"{"version": 99, "accounts": []}"#).unwrap();
        assert!(matches!(AccountStore::load(&path), Err(AccountStoreError::Version { version: 99, .. })));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
