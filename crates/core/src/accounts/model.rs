//! What an account is. Holds NO secrets: those live in the OS credential
//! store (see `secrets`), keyed by [`Account::id`].

use serde::{Deserialize, Serialize};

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
    /// The disks of this computer. Built in: never saved.
    Local,
}

impl Provider {
    /// Name as stored in the account file and sent to the UI.
    pub fn as_str(self) -> &'static str {
        match self {
            Provider::AzureBlob => "azure_blob",
            Provider::S3 => "s3",
            Provider::OneDrive => "onedrive",
            Provider::SharePoint => "sharepoint",
            Provider::Local => "local",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthConfig {
    /// Nothing to sign in to: this computer.
    None,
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

/// Id of the built-in account for this computer. Other ids are 16 characters.
pub const LOCAL_ACCOUNT_ID: &str = "local";

pub fn new_account_id() -> String {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("OS random number generator unavailable");
    b.iter().map(|x| format!("{x:02x}")).collect()
}
