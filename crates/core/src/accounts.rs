//! Configured storage accounts, persisted as JSON. Holds NO secrets: those
//! live in the OS credential store (see `secrets`), keyed by `Account::id`.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

const FILE_VERSION: u32 = 1;

/// Which kind of storage an account is. Files written before other kinds
/// existed have no `provider` and are Azure Blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    #[default]
    AzureBlob,
    /// Amazon S3, or an S3-compatible service at a custom endpoint.
    S3,
    /// The signed-in user's OneDrive (Microsoft Graph).
    #[serde(rename = "onedrive")]
    OneDrive,
    /// Document libraries of one SharePoint Online site (Microsoft Graph).
    #[serde(rename = "sharepoint")]
    SharePoint,
}

impl Provider {
    /// Name as stored in the account file and sent to the UI.
    pub fn as_str(self) -> &'static str {
        match self {
            Provider::AzureBlob => "azure_blob",
            Provider::S3 => "s3",
            Provider::OneDrive => "onedrive",
            Provider::SharePoint => "sharepoint",
        }
    }

    /// Check a name for a new container against this provider's rules.
    pub fn validate_root_name(self, name: &str) -> Result<(), String> {
        match self {
            Provider::AzureBlob => crate::azure::blob::validate_container_name(name),
            Provider::S3 => crate::s3::validate_bucket_name(name),
            Provider::OneDrive | Provider::SharePoint => {
                Err("drives and document libraries can't be created from this app".into())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthConfig {
    /// Secret (connection string, account key form or SAS form) in keychain.
    ConnectionString,
    /// Entra ID sign-in; refresh token in keychain.
    Entra { tenant_id: String, client_id: String },
    /// S3 access key pair in keychain. `endpoint` is set for S3-compatible
    /// services; `bucket` limits the account to one bucket.
    S3 {
        region: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        endpoint: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bucket: Option<String>,
    },
    /// Entra ID sign-in for Microsoft Graph; refresh token in keychain.
    /// `site_id` / `site_url` name the SharePoint site (unset for OneDrive).
    Graph {
        tenant_id: String,
        client_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        site_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        site_url: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// Stable random id; keychain key prefix.
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub provider: Provider,
    pub account_name: String,
    /// Service endpoint, e.g. `https://acct.blob.core.windows.net/`.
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
            provider: Provider::AzureBlob,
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
    fn file_without_provider_loads_as_azure_blob() {
        let path = temp_file("old");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = r#"{"version":1,"accounts":[{"id":"ab12","display_name":"Prod","account_name":"acct",
            "blob_endpoint":"https://acct.blob.core.windows.net/","auth":{"type":"connection_string"}}]}"#;
        fs::write(&path, old).unwrap();
        let s = AccountStore::load(&path).unwrap();
        assert_eq!(s.list()[0].provider, Provider::AzureBlob);
        assert_eq!(s.list()[0].display_name, "Prod");
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn s3_account_roundtrips_without_secret_fields() {
        let path = temp_file("s3");
        let mut s = AccountStore::load(&path).unwrap();
        let mut a = acct("Archive", AuthConfig::S3 { region: "eu-west-2".into(), endpoint: None, bucket: Some("logs".into()) });
        a.provider = Provider::S3;
        s.add(a.clone()).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"provider\": \"s3\"") && text.contains("\"type\": \"s3\""), "{text}");
        assert!(!text.contains("endpoint\": null"), "unset options are left out: {text}");
        for forbidden in ["key", "token", "secret", "password"] {
            assert!(!text.to_lowercase().contains(forbidden), "found '{forbidden}' in {text}");
        }
        assert_eq!(AccountStore::load(&path).unwrap().list(), &[a]);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn graph_accounts_roundtrip() {
        let path = temp_file("graph");
        let mut s = AccountStore::load(&path).unwrap();
        let graph = |site: Option<&str>| AuthConfig::Graph {
            tenant_id: "t".into(),
            client_id: "c".into(),
            site_id: site.map(|_| "host,1,2".into()),
            site_url: site.map(str::to_owned),
        };
        let mut mine = acct("Mine", graph(None));
        mine.provider = Provider::OneDrive;
        let mut team = acct("Team", graph(Some("https://contoso.sharepoint.com/sites/Team")));
        team.provider = Provider::SharePoint;
        s.add(mine.clone()).unwrap();
        s.add(team.clone()).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"provider\": \"onedrive\"") && text.contains("\"provider\": \"sharepoint\""), "{text}");
        assert!(text.contains("\"type\": \"graph\""), "{text}");
        assert_eq!(AccountStore::load(&path).unwrap().list(), &[mine, team]);
        assert!(Provider::SharePoint.validate_root_name("docs").is_err());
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
