//! From an account to a connected [`Storage`] client: the one place that
//! knows every backend and which secret each kind of account keeps.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use url::Url;

use super::{Account, AuthConfig, Provider};
use crate::{
    backends::{
        azure::{
            blob::validate_container_name,
            client::{client_from_conn_string, client_from_entra},
        },
        graph::{DriveSet, GraphClient},
        s3::{self, S3Config},
    },
    secrets::{self, SecretKind},
    storage::{Storage, StorageError},
    ConnectionString, EntraConfig, EntraCredential, Prompt, RefreshListener, ONEDRIVE_SCOPE, OWN_FILES_SCOPE, SHAREPOINT_SCOPE,
    SHARED_CLIENT_ID,
};

/// Why an account could not be added, connected or changed.
#[derive(Debug, thiserror::Error)]
pub enum AccountError {
    /// The request itself is wrong; the message says how.
    #[error("{0}")]
    Invalid(String),
    /// The user has to sign in (again).
    #[error("{0}")]
    SignIn(String),
    #[error("{0}")]
    Storage(#[from] StorageError),
    /// Something on this machine failed: keychain, account file.
    #[error("{0}")]
    Internal(String),
}

impl AccountError {
    pub(super) fn invalid(m: impl ToString) -> Self {
        Self::Invalid(m.to_string())
    }
    pub(super) fn sign_in(m: impl ToString) -> Self {
        Self::SignIn(m.to_string())
    }
    pub(super) fn internal(m: impl ToString) -> Self {
        Self::Internal(m.to_string())
    }
}

pub type Result<T> = std::result::Result<T, AccountError>;

/// Shows the sign-in page to the user; the app decides how.
pub type BrowserOpener = Arc<dyn Fn(&Url) -> std::io::Result<()> + Send + Sync>;

/// Check a name for a new container against the provider's rules.
pub fn validate_root_name(provider: Provider, name: &str) -> std::result::Result<(), String> {
    match provider {
        Provider::AzureBlob => validate_container_name(name),
        Provider::S3 => s3::validate_bucket_name(name),
        Provider::OneDrive | Provider::SharePoint => Err("drives and document libraries can't be created from this app".into()),
        Provider::Local => Err("drives can't be created".into()),
    }
}

/// Connect an account with the secrets saved for it.
pub async fn connect(account: &Account) -> Result<Arc<dyn Storage>> {
    match account.provider {
        Provider::AzureBlob => connect_azure(account).await,
        Provider::S3 => connect_s3(account),
        Provider::OneDrive | Provider::SharePoint => connect_graph(account).await,
        // `AccountService` has its client from the start.
        Provider::Local => Err(AccountError::internal("this computer is not an account to connect to")),
    }
}

/// Sign the user in again and connect; saves the new session.
pub async fn sign_in(account: &Account, open_browser: &BrowserOpener) -> Result<Arc<dyn Storage>> {
    match &account.auth {
        AuthConfig::Entra { tenant_id, client_id } => {
            let cred = interactive_sign_in(EntraConfig::storage(tenant_id.clone(), client_id.clone()), open_browser).await?;
            save_session(&account.id, &cred).await?;
            azure_entra_client(account, cred)
        }
        AuthConfig::Graph { tenant_id, client_id, site_id, .. } => {
            let cred = interactive_sign_in(graph_config(account.provider, tenant_id, client_id), open_browser).await?;
            save_session(&account.id, &cred).await?;
            Ok(graph_client(&account.id, cred, drive_set(site_id.as_deref())))
        }
        _ => Err(AccountError::invalid("account does not use Entra sign-in")),
    }
}

// ---------- Entra sessions ----------

pub(super) async fn interactive_sign_in(cfg: EntraConfig, open_browser: &BrowserOpener) -> Result<EntraCredential> {
    let mut result = EntraCredential::sign_in_interactive(cfg.clone(), |url| open_browser(url)).await;
    if cfg.prompt != Prompt::Login && result.as_ref().is_err_and(|e| e.is_stale_browser_session()) {
        let cfg = EntraConfig { prompt: Prompt::Login, ..cfg };
        result = EntraCredential::sign_in_interactive(cfg, |url| open_browser(url)).await;
    }
    result.map_err(AccountError::sign_in)
}

async fn save_session(account_id: &str, cred: &EntraCredential) -> Result<()> {
    secrets::set(account_id, SecretKind::RefreshToken, &cred.refresh_token().await).map_err(AccountError::internal)
}

/// Resume the saved session. Entra may rotate the token, so it is saved again.
pub(super) async fn restore_session(account_id: &str, cfg: EntraConfig) -> Result<EntraCredential> {
    let refresh_token = secrets::get(account_id, SecretKind::RefreshToken)
        .map_err(AccountError::internal)?
        .ok_or_else(|| AccountError::sign_in("not signed in"))?;
    let cred = EntraCredential::from_refresh_token(cfg, &refresh_token)
        .await
        .map_err(|e| {
            if e.is_network() {
                StorageError::new(crate::storage::ErrorKind::Interrupted, e.to_string()).into()
            } else {
                AccountError::sign_in(format!("session expired: {e}"))
            }
        })?;
    save_session(account_id, &cred).await?;
    Ok(cred)
}

/// Persist rotated refresh tokens; failures are logged, not fatal.
fn refresh_saver(account_id: String) -> RefreshListener {
    Arc::new(move |rt: &str| {
        if let Err(e) = secrets::set(&account_id, SecretKind::RefreshToken, rt) {
            eprintln!("warning: could not save refreshed token for {account_id}: {e}");
        }
    })
}

// ---------- Azure Blob ----------

async fn connect_azure(account: &Account) -> Result<Arc<dyn Storage>> {
    match &account.auth {
        AuthConfig::ConnectionString => {
            let secret = secrets::get(&account.id, SecretKind::ConnectionString)
                .map_err(AccountError::internal)?
                .ok_or_else(|| AccountError::internal("connection string missing from keychain; remove and re-add the account"))?;
            azure_key_client(&ConnectionString::parse(&secret).map_err(AccountError::internal)?)
        }
        AuthConfig::Entra { tenant_id, client_id } => {
            let cred = restore_session(&account.id, EntraConfig::storage(tenant_id.clone(), client_id.clone())).await?;
            azure_entra_client(account, cred)
        }
        AuthConfig::None | AuthConfig::S3 { .. } | AuthConfig::Graph { .. } => {
            Err(AccountError::internal("this Azure account has another kind of sign-in; remove and re-add it"))
        }
    }
}

pub(super) fn azure_key_client(cs: &ConnectionString) -> Result<Arc<dyn Storage>> {
    Ok(Arc::new(client_from_conn_string(cs).map_err(StorageError::from)?))
}

/// Client for a signed-in session that saves its own token rotations.
pub(super) fn azure_entra_client(account: &Account, cred: EntraCredential) -> Result<Arc<dyn Storage>> {
    let cred = cred.with_refresh_listener(refresh_saver(account.id.clone()));
    let url = Url::parse(&account.blob_endpoint).map_err(AccountError::internal)?;
    Ok(Arc::new(client_from_entra(url, Arc::new(cred)).map_err(StorageError::from)?))
}

// ---------- Amazon S3 ----------

/// The two halves of an S3 access key, as kept in the keychain.
#[derive(Serialize, Deserialize)]
pub(super) struct S3Keys {
    pub access_key_id: String,
    pub secret_access_key: String,
}

fn connect_s3(account: &Account) -> Result<Arc<dyn Storage>> {
    let AuthConfig::S3 { region, endpoint, bucket } = &account.auth else {
        return Err(AccountError::internal("this S3 account has no S3 settings; remove and re-add it"));
    };
    let secret = secrets::get(&account.id, SecretKind::S3Credentials)
        .map_err(AccountError::internal)?
        .ok_or_else(|| AccountError::internal("access key missing from keychain; remove and re-add the account"))?;
    let keys: S3Keys = serde_json::from_str(&secret)
        .map_err(|_| AccountError::internal("stored access key is unreadable; remove and re-add the account"))?;
    s3_client(&keys, region, endpoint.as_deref(), bucket.as_deref())
}

pub(super) fn s3_client(keys: &S3Keys, region: &str, endpoint: Option<&str>, bucket: Option<&str>) -> Result<Arc<dyn Storage>> {
    Ok(s3::client_from_config(&S3Config {
        access_key_id: keys.access_key_id.clone(),
        secret_access_key: keys.secret_access_key.clone(),
        region: region.to_string(),
        endpoint: endpoint.map(str::to_owned),
        bucket: bucket.map(str::to_owned),
    })?)
}

// ---------- Microsoft Graph ----------

async fn connect_graph(account: &Account) -> Result<Arc<dyn Storage>> {
    let AuthConfig::Graph { tenant_id, client_id, site_id, .. } = &account.auth else {
        return Err(AccountError::internal("this account has no Microsoft sign-in settings; remove and re-add it"));
    };
    let drives = match (account.provider, site_id) {
        (Provider::SharePoint, None) => {
            return Err(AccountError::internal("this SharePoint account has no site; remove and re-add it"));
        }
        (Provider::SharePoint, Some(id)) => drive_set(Some(id)),
        _ => DriveSet::Mine,
    };
    let cred = restore_session(&account.id, graph_config(account.provider, tenant_id, client_id)).await?;
    Ok(graph_client(&account.id, cred, drives))
}

/// Sign-in settings for a Microsoft Graph account: OneDrive asks for the
/// user's files, SharePoint also for looking sites up. A registration of the
/// user's own was set up with the wider OneDrive permission, so it keeps that.
pub(super) fn graph_config(provider: Provider, tenant_id: &str, client_id: &str) -> EntraConfig {
    EntraConfig {
        tenant_id: tenant_id.to_string(),
        client_id: client_id.to_string(),
        scope: graph_scope(provider, client_id),
        prompt: Prompt::SelectAccount,
    }
}

fn graph_scope(provider: Provider, client_id: &str) -> &'static str {
    match provider {
        Provider::SharePoint => SHAREPOINT_SCOPE,
        _ if client_id == SHARED_CLIENT_ID => OWN_FILES_SCOPE,
        _ => ONEDRIVE_SCOPE,
    }
}

/// Tenant and client to sign in with. Without a client ID this app's shared
/// registration is used; a tenant ID then only says which organization.
pub(super) fn graph_registration(provider: Provider, tenant_id: &str, client_id: &str) -> Result<(String, String)> {
    // Personal Microsoft accounts have a OneDrive but no SharePoint.
    let any_tenant = if provider == Provider::SharePoint { "organizations" } else { "common" };
    match (tenant_id.trim(), client_id.trim()) {
        ("", "") => Ok((any_tenant.to_string(), SHARED_CLIENT_ID.to_string())),
        ("", _) => Err(AccountError::invalid("enter the tenant ID that goes with your client ID")),
        (tenant, "") => Ok((tenant.to_string(), SHARED_CLIENT_ID.to_string())),
        (tenant, client) => Ok((tenant.to_string(), client.to_string())),
    }
}

/// Link an administrator opens to approve this app for their organization.
pub fn admin_approval_link(provider: Provider) -> String {
    crate::admin_approval_url(graph_scope(provider, SHARED_CLIENT_ID)).to_string()
}

/// The site's document libraries, or the user's own drives without a site.
pub(super) fn drive_set(site_id: Option<&str>) -> DriveSet {
    match site_id {
        Some(id) => DriveSet::Site { site_id: id.to_string() },
        None => DriveSet::Mine,
    }
}

fn graph_client(account_id: &str, cred: EntraCredential, drives: DriveSet) -> Arc<dyn Storage> {
    let cred = cred.with_refresh_listener(refresh_saver(account_id.to_string()));
    Arc::new(GraphClient::new(Arc::new(cred), drives))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_registration_fills_in_and_asks_for_less() {
        let reg = |p, t, c| graph_registration(p, t, c).unwrap();
        let shared = SHARED_CLIENT_ID.to_string();
        assert_eq!(reg(Provider::OneDrive, "", " "), ("common".into(), shared.clone()));
        assert_eq!(reg(Provider::SharePoint, "", ""), ("organizations".into(), shared.clone()));
        assert_eq!(reg(Provider::SharePoint, " t ", ""), ("t".into(), shared));
        assert_eq!(reg(Provider::OneDrive, "t", "c"), ("t".into(), "c".into()));
        assert!(graph_registration(Provider::OneDrive, "", "c").is_err());

        assert_eq!(graph_config(Provider::OneDrive, "common", SHARED_CLIENT_ID).scope, OWN_FILES_SCOPE);
        // Accounts added with the user's own registration keep what it was set up for.
        assert_eq!(graph_config(Provider::OneDrive, "t", "c").scope, ONEDRIVE_SCOPE);
        assert_eq!(graph_config(Provider::SharePoint, "t", SHARED_CLIENT_ID).scope, SHAREPOINT_SCOPE);
    }

    #[test]
    fn root_names_follow_the_provider() {
        assert!(validate_root_name(Provider::AzureBlob, "logs").is_ok());
        assert!(validate_root_name(Provider::AzureBlob, "a.b.c").is_err(), "dots are for buckets only");
        assert!(validate_root_name(Provider::S3, "a.b.c").is_ok());
        assert!(validate_root_name(Provider::OneDrive, "docs").is_err());
        assert!(validate_root_name(Provider::SharePoint, "docs").is_err());
    }
}
