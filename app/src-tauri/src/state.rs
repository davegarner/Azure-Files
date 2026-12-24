//! App state and Tauri commands for account management and listing.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use azure_blob_core::{
    accounts::{new_account_id, Account, AccountStore, AuthConfig, Provider},
    client_from_conn_string, client_from_entra,
    graph::{DriveSet, GraphClient},
    s3::{self, S3Config},
    secrets::{self, SecretKind},
    ConnectionString, EntraConfig, EntraCredential, FolderStats, ListPage, Storage, StorageError, ONEDRIVE_SCOPE,
    SHAREPOINT_SCOPE,
};
use serde::Serialize;
use tauri::State;

/// A client being built (or built) for one account; building it may refresh
/// an Entra token, so each account builds alone without blocking others.
type ClientCell = Arc<tokio::sync::OnceCell<Arc<dyn Storage>>>;

pub struct AppState {
    store: Mutex<AccountStore>,
    /// Connected clients by account id. Dropped on remove / re-sign-in. The
    /// map lock is only held to look up or replace a cell, never while building.
    clients: Mutex<HashMap<String, ClientCell>>,
}

impl AppState {
    pub fn load(accounts_file: PathBuf) -> Result<Self, String> {
        let store = AccountStore::load(accounts_file).map_err(|e| e.to_string())?;
        Ok(Self { store: Mutex::new(store), clients: Mutex::new(HashMap::new()) })
    }

    /// The connected client for an account (built from stored secrets on first use).
    pub(crate) async fn client(&self, account_id: &str) -> Result<Arc<dyn Storage>, CommandError> {
        let account = self.account(account_id)?;
        client_for(self, &account).await
    }

    fn client_cell(&self, account_id: &str) -> ClientCell {
        self.clients.lock().expect("clients lock").entry(account_id.to_string()).or_default().clone()
    }

    /// Use `client` for the account from now on (after sign-in / add).
    fn set_client(&self, account_id: &str, client: Arc<dyn Storage>) {
        let cell = Arc::new(tokio::sync::OnceCell::new_with(Some(client)));
        self.clients.lock().expect("clients lock").insert(account_id.to_string(), cell);
    }

    /// Forget the account's client; the next use builds a new one.
    fn drop_client(&self, account_id: &str) {
        self.clients.lock().expect("clients lock").remove(account_id);
    }

    pub(crate) fn account(&self, id: &str) -> Result<Account, CommandError> {
        self.store
            .lock()
            .expect("account store lock")
            .get(id)
            .cloned()
            .ok_or_else(|| CommandError::invalid(format!("no account with id {id}")))
    }
}

/// Error returned to the UI. `code` drives UI behaviour (e.g. show "Sign in").
#[derive(Debug, Serialize)]
pub struct CommandError {
    code: &'static str,
    message: String,
}

impl CommandError {
    pub(crate) fn invalid(m: impl Into<String>) -> Self {
        Self { code: "invalid_input", message: m.into() }
    }
    pub(crate) fn sign_in(m: impl Into<String>) -> Self {
        Self { code: "sign_in_required", message: m.into() }
    }
    pub(crate) fn message(&self) -> &str {
        &self.message
    }
    pub(crate) fn storage(e: StorageError) -> Self {
        if e.is_auth() {
            return Self::sign_in(e.to_string());
        }
        Self { code: "storage", message: e.to_string() }
    }
    /// Invalid requests keep their message; backend failures are mapped like
    /// any storage error (an expired sign-in asks the user to sign in).
    pub(crate) fn op(e: azure_blob_core::ops::OpError) -> Self {
        match e {
            azure_blob_core::ops::OpError::Invalid(m) => Self::invalid(m),
            azure_blob_core::ops::OpError::Storage(e) => Self::storage(e),
        }
    }
    pub(crate) fn internal(m: impl ToString) -> Self {
        Self { code: "internal", message: m.to_string() }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    id: String,
    display_name: String,
    provider: &'static str,
    account_name: String,
    auth_type: &'static str,
    tenant_id: Option<String>,
    client_id: Option<String>,
}

impl From<&Account> for AccountView {
    fn from(a: &Account) -> Self {
        let (auth_type, tenant_id, client_id) = match &a.auth {
            AuthConfig::ConnectionString => ("connection_string", None, None),
            AuthConfig::Entra { tenant_id, client_id } => ("entra", Some(tenant_id.clone()), Some(client_id.clone())),
            AuthConfig::S3 { .. } => ("access_key", None, None),
            AuthConfig::Graph { tenant_id, client_id, .. } => ("entra", Some(tenant_id.clone()), Some(client_id.clone())),
        };
        Self {
            id: a.id.clone(),
            display_name: a.display_name.clone(),
            provider: a.provider.as_str(),
            account_name: a.account_name.clone(),
            auth_type,
            tenant_id,
            client_id,
        }
    }
}

fn entra_endpoint(account_name: &str) -> String {
    format!("https://{account_name}.blob.core.windows.net/")
}

fn valid_account_name(n: &str) -> bool {
    (3..=24).contains(&n.len()) && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

/// Persist rotated refresh tokens; failures are logged, not fatal.
fn refresh_saver(account_id: String) -> azure_blob_core::RefreshListener {
    Arc::new(move |rt: &str| {
        if let Err(e) = secrets::set(&account_id, SecretKind::RefreshToken, rt) {
            eprintln!("warning: could not save refreshed token for {account_id}: {e}");
        }
    })
}

async fn interactive_sign_in(cfg: EntraConfig) -> Result<EntraCredential, CommandError> {
    EntraCredential::sign_in_interactive(cfg, |url| {
        tauri_plugin_opener::open_url(url.as_str(), None::<&str>).map_err(std::io::Error::other)
    })
    .await
    .map_err(|e| CommandError::sign_in(e.to_string()))
}

fn entra_client(endpoint: &str, cred: EntraCredential) -> Result<Arc<dyn Storage>, CommandError> {
    let url = url::Url::parse(endpoint).map_err(CommandError::internal)?;
    let client = client_from_entra(url, Arc::new(cred)).map_err(|e| CommandError::storage(e.into()))?;
    Ok(Arc::new(client))
}

/// Cached client, or build one from stored secrets. Concurrent callers for
/// the same account share one build; a failed build is retried next call.
pub(crate) async fn client_for(state: &AppState, account: &Account) -> Result<Arc<dyn Storage>, CommandError> {
    state.client_cell(&account.id).get_or_try_init(|| build_client(account)).await.cloned()
}

async fn build_client(account: &Account) -> Result<Arc<dyn Storage>, CommandError> {
    match account.provider {
        Provider::AzureBlob => build_azure_client(account).await,
        Provider::S3 => build_s3_client(account),
        Provider::OneDrive | Provider::SharePoint => build_graph_client(account).await,
    }
}

/// Sign-in settings for a Microsoft Graph account: OneDrive asks for the
/// user's files, SharePoint also for looking sites up.
fn graph_config(provider: Provider, tenant_id: &str, client_id: &str) -> EntraConfig {
    let scope = if provider == Provider::SharePoint { SHAREPOINT_SCOPE } else { ONEDRIVE_SCOPE };
    EntraConfig { tenant_id: tenant_id.to_string(), client_id: client_id.to_string(), scope }
}

fn graph_client(account_id: &str, cred: EntraCredential, drives: DriveSet) -> Arc<dyn Storage> {
    let cred = cred.with_refresh_listener(refresh_saver(account_id.to_string()));
    Arc::new(GraphClient::new(Arc::new(cred), drives))
}

async fn build_graph_client(account: &Account) -> Result<Arc<dyn Storage>, CommandError> {
    let AuthConfig::Graph { tenant_id, client_id, site_id, .. } = &account.auth else {
        return Err(CommandError::internal("this account has no Microsoft sign-in settings; remove and re-add it"));
    };
    let drives = match (account.provider, site_id) {
        (Provider::SharePoint, Some(id)) => DriveSet::Site { site_id: id.clone() },
        (Provider::SharePoint, None) => {
            return Err(CommandError::internal("this SharePoint account has no site; remove and re-add it"));
        }
        _ => DriveSet::Mine,
    };
    let rt = secrets::get(&account.id, SecretKind::RefreshToken)
        .map_err(CommandError::internal)?
        .ok_or_else(|| CommandError::sign_in("not signed in"))?;
    let cred = EntraCredential::from_refresh_token(graph_config(account.provider, tenant_id, client_id), &rt)
        .await
        .map_err(|e| CommandError::sign_in(format!("session expired: {e}")))?;
    secrets::set(&account.id, SecretKind::RefreshToken, &cred.refresh_token().await).map_err(CommandError::internal)?;
    Ok(graph_client(&account.id, cred, drives))
}

/// The two halves of an S3 access key, as kept in the keychain.
#[derive(serde::Serialize, serde::Deserialize)]
struct S3Keys {
    access_key_id: String,
    secret_access_key: String,
}

fn build_s3_client(account: &Account) -> Result<Arc<dyn Storage>, CommandError> {
    let AuthConfig::S3 { region, endpoint, bucket } = &account.auth else {
        return Err(CommandError::internal("this S3 account has no S3 settings; remove and re-add it"));
    };
    let secret = secrets::get(&account.id, SecretKind::S3Credentials)
        .map_err(CommandError::internal)?
        .ok_or_else(|| CommandError::internal("access key missing from keychain; remove and re-add the account"))?;
    let keys: S3Keys = serde_json::from_str(&secret)
        .map_err(|_| CommandError::internal("stored access key is unreadable; remove and re-add the account"))?;
    s3::client_from_config(&S3Config {
        access_key_id: keys.access_key_id,
        secret_access_key: keys.secret_access_key,
        region: region.clone(),
        endpoint: endpoint.clone(),
        bucket: bucket.clone(),
    })
    .map_err(CommandError::storage)
}

async fn build_azure_client(account: &Account) -> Result<Arc<dyn Storage>, CommandError> {
    let client: Arc<dyn Storage> = match &account.auth {
        AuthConfig::ConnectionString => {
            let secret = secrets::get(&account.id, SecretKind::ConnectionString)
                .map_err(CommandError::internal)?
                .ok_or_else(|| CommandError::internal("connection string missing from keychain; remove and re-add the account"))?;
            let cs = ConnectionString::parse(&secret).map_err(CommandError::internal)?;
            Arc::new(client_from_conn_string(&cs).map_err(|e| CommandError::storage(e.into()))?)
        }
        AuthConfig::Entra { tenant_id, client_id } => {
            let rt = secrets::get(&account.id, SecretKind::RefreshToken)
                .map_err(CommandError::internal)?
                .ok_or_else(|| CommandError::sign_in("not signed in"))?;
            let cfg = EntraConfig::storage(tenant_id.clone(), client_id.clone());
            let cred = EntraCredential::from_refresh_token(cfg, &rt)
                .await
                .map_err(|e| CommandError::sign_in(format!("session expired: {e}")))?;
            secrets::set(&account.id, SecretKind::RefreshToken, &cred.refresh_token().await)
                .map_err(CommandError::internal)?;
            entra_client(&account.blob_endpoint, cred.with_refresh_listener(refresh_saver(account.id.clone())))?
        }
        AuthConfig::S3 { .. } | AuthConfig::Graph { .. } => {
            return Err(CommandError::internal("this Azure account has another kind of sign-in; remove and re-add it"));
        }
    };
    Ok(client)
}

/// Save account + secret; roll back the secret if the account file write fails.
fn persist_new(state: &AppState, account: &Account, kind: SecretKind, secret: &str) -> Result<(), CommandError> {
    secrets::set(&account.id, kind, secret).map_err(CommandError::internal)?;
    if let Err(e) = state.store.lock().expect("account store lock").add(account.clone()) {
        let _ = secrets::delete_all(&account.id);
        return Err(CommandError::invalid(e.to_string()));
    }
    Ok(())
}

#[tauri::command]
pub fn list_accounts(state: State<'_, AppState>) -> Vec<AccountView> {
    state.store.lock().expect("account store lock").list().iter().map(AccountView::from).collect()
}

#[tauri::command]
pub async fn add_connection_string_account(
    state: State<'_, AppState>,
    display_name: String,
    connection_string: String,
) -> Result<AccountView, CommandError> {
    let display_name = display_name.trim().to_string();
    if display_name.is_empty() {
        return Err(CommandError::invalid("display name is required"));
    }
    let cs = ConnectionString::parse(&connection_string).map_err(|e| CommandError::invalid(e.to_string()))?;
    let client: Arc<dyn Storage> = Arc::new(client_from_conn_string(&cs).map_err(|e| CommandError::storage(e.into()))?);
    // Prove the credentials work before saving anything.
    client.list_roots().await.map_err(CommandError::storage)?;

    let account = Account {
        id: new_account_id(),
        display_name,
        provider: Provider::AzureBlob,
        account_name: cs.account_name.clone(),
        blob_endpoint: cs.blob_endpoint.to_string(),
        auth: AuthConfig::ConnectionString,
    };
    persist_new(&state, &account, SecretKind::ConnectionString, connection_string.trim())?;
    state.set_client(&account.id, client);
    Ok(AccountView::from(&account))
}

#[tauri::command]
pub async fn add_entra_account(
    state: State<'_, AppState>,
    display_name: String,
    account_name: String,
    tenant_id: String,
    client_id: String,
) -> Result<AccountView, CommandError> {
    let display_name = display_name.trim().to_string();
    let account_name = account_name.trim().to_ascii_lowercase();
    if display_name.is_empty() {
        return Err(CommandError::invalid("display name is required"));
    }
    if !valid_account_name(&account_name) {
        return Err(CommandError::invalid("storage account name must be 3-24 lowercase letters or digits"));
    }
    let (tenant_id, client_id) = (tenant_id.trim().to_string(), client_id.trim().to_string());
    if tenant_id.is_empty() || client_id.is_empty() {
        return Err(CommandError::invalid("tenant ID and client ID are required"));
    }

    let cred = interactive_sign_in(EntraConfig::storage(tenant_id.clone(), client_id.clone())).await?;
    let refresh_token = cred.refresh_token().await;
    let account = Account {
        id: new_account_id(),
        display_name,
        provider: Provider::AzureBlob,
        account_name: account_name.clone(),
        blob_endpoint: entra_endpoint(&account_name),
        auth: AuthConfig::Entra { tenant_id, client_id },
    };
    let client = entra_client(&account.blob_endpoint, cred.with_refresh_listener(refresh_saver(account.id.clone())))?;
    // Prove access (RBAC data role) before saving anything.
    client.list_roots().await.map_err(CommandError::storage)?;

    persist_new(&state, &account, SecretKind::RefreshToken, &refresh_token)?;
    state.set_client(&account.id, client);
    Ok(AccountView::from(&account))
}

/// Add an Amazon S3 account, or an S3-compatible one when `endpoint` is given.
/// `bucket` limits it to one bucket, for keys that may not list buckets.
#[tauri::command]
pub async fn add_s3_account(
    state: State<'_, AppState>,
    display_name: String,
    access_key_id: String,
    secret_access_key: String,
    region: String,
    endpoint: Option<String>,
    bucket: Option<String>,
) -> Result<AccountView, CommandError> {
    let trimmed = |s: Option<String>| s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let display_name = display_name.trim().to_string();
    let keys = S3Keys { access_key_id: access_key_id.trim().to_string(), secret_access_key: secret_access_key.trim().to_string() };
    let (endpoint, bucket) = (trimmed(endpoint), trimmed(bucket));
    let region = trimmed(Some(region)).unwrap_or_else(|| s3::DEFAULT_REGION.to_string());
    if display_name.is_empty() {
        return Err(CommandError::invalid("display name is required"));
    }
    if keys.access_key_id.is_empty() || keys.secret_access_key.is_empty() {
        return Err(CommandError::invalid("access key ID and secret access key are required"));
    }
    let host = match &endpoint {
        Some(e) => Some(s3::endpoint_host(e).ok_or_else(|| CommandError::invalid("endpoint must be an http or https address"))?),
        None => None,
    };
    if let Some(b) = &bucket {
        Provider::S3.validate_root_name(b).map_err(CommandError::invalid)?;
    }

    let config = S3Config {
        access_key_id: keys.access_key_id.clone(),
        secret_access_key: keys.secret_access_key.clone(),
        region: region.clone(),
        endpoint: endpoint.clone(),
        bucket: bucket.clone(),
    };
    let client = s3::client_from_config(&config).map_err(CommandError::storage)?;
    // Prove the key works before saving anything.
    client.list_roots().await.map_err(CommandError::storage)?;

    let account = Account {
        id: new_account_id(),
        display_name,
        provider: Provider::S3,
        // What the account list shows next to the name.
        account_name: host.clone().unwrap_or_else(|| format!("Amazon S3 {region}")),
        blob_endpoint: endpoint.clone().unwrap_or_else(|| format!("https://s3.{region}.amazonaws.com/")),
        auth: AuthConfig::S3 { region, endpoint, bucket },
    };
    let secret = serde_json::to_string(&keys).map_err(CommandError::internal)?;
    persist_new(&state, &account, SecretKind::S3Credentials, &secret)?;
    state.set_client(&account.id, client);
    Ok(AccountView::from(&account))
}

/// Add a OneDrive account, or (with `site_url`) the document libraries of a
/// SharePoint Online site. Signs in with Entra ID for Microsoft Graph.
#[tauri::command]
pub async fn add_graph_account(
    state: State<'_, AppState>,
    display_name: String,
    tenant_id: String,
    client_id: String,
    site_url: Option<String>,
) -> Result<AccountView, CommandError> {
    let display_name = display_name.trim().to_string();
    let (tenant_id, client_id) = (tenant_id.trim().to_string(), client_id.trim().to_string());
    let site_url = site_url.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if display_name.is_empty() {
        return Err(CommandError::invalid("display name is required"));
    }
    if tenant_id.is_empty() || client_id.is_empty() {
        return Err(CommandError::invalid("tenant ID and client ID are required"));
    }
    let provider = if site_url.is_some() { Provider::SharePoint } else { Provider::OneDrive };

    let cred = Arc::new(interactive_sign_in(graph_config(provider, &tenant_id, &client_id)).await?);
    let refresh_token = cred.refresh_token().await;
    // Find the site while signed in; its id is what the account keeps.
    let site = match &site_url {
        Some(url) => Some(
            GraphClient::new(cred.clone(), DriveSet::Mine).resolve_site(url).await.map_err(|e| {
                CommandError::invalid(format!("Couldn't find a SharePoint site at that address: {e}"))
            })?,
        ),
        None => None,
    };
    let drives = match &site {
        Some(s) => DriveSet::Site { site_id: s.id.clone() },
        None => DriveSet::Mine,
    };
    // Prove access before saving anything.
    GraphClient::new(cred.clone(), drives.clone()).list_roots().await.map_err(CommandError::storage)?;

    let account = Account {
        id: new_account_id(),
        display_name,
        provider,
        // What the account list shows next to the name.
        account_name: match &site {
            Some(s) => s.display_name.clone().unwrap_or_else(|| "SharePoint".to_string()),
            None => "OneDrive".to_string(),
        },
        blob_endpoint: site_url.clone().unwrap_or_else(|| "https://graph.microsoft.com/".to_string()),
        auth: AuthConfig::Graph { tenant_id: tenant_id.clone(), client_id: client_id.clone(), site_id: site.map(|s| s.id), site_url },
    };
    persist_new(&state, &account, SecretKind::RefreshToken, &refresh_token)?;
    // A fresh session that saves its own token rotations from here on.
    state.drop_client(&account.id);
    Ok(AccountView::from(&account))
}

/// Re-run interactive sign-in for an existing Entra account.
#[tauri::command]
pub async fn sign_in(state: State<'_, AppState>, account_id: String) -> Result<(), CommandError> {
    let account = state.account(&account_id)?;
    let client = match &account.auth {
        AuthConfig::Entra { tenant_id, client_id } => {
            let cred = interactive_sign_in(EntraConfig::storage(tenant_id.clone(), client_id.clone())).await?;
            secrets::set(&account.id, SecretKind::RefreshToken, &cred.refresh_token().await)
                .map_err(CommandError::internal)?;
            entra_client(&account.blob_endpoint, cred.with_refresh_listener(refresh_saver(account.id.clone())))?
        }
        AuthConfig::Graph { tenant_id, client_id, site_id, .. } => {
            let cred = interactive_sign_in(graph_config(account.provider, tenant_id, client_id)).await?;
            secrets::set(&account.id, SecretKind::RefreshToken, &cred.refresh_token().await)
                .map_err(CommandError::internal)?;
            let drives = match site_id {
                Some(id) => DriveSet::Site { site_id: id.clone() },
                None => DriveSet::Mine,
            };
            graph_client(&account.id, cred, drives)
        }
        _ => return Err(CommandError::invalid("account does not use Entra sign-in")),
    };
    state.set_client(&account.id, client);
    Ok(())
}

#[tauri::command]
pub async fn remove_account(state: State<'_, AppState>, account_id: String) -> Result<(), CommandError> {
    state
        .store
        .lock()
        .expect("account store lock")
        .remove(&account_id)
        .map_err(|e| CommandError::invalid(e.to_string()))?;
    state.drop_client(&account_id);
    secrets::delete_all(&account_id).map_err(CommandError::internal)
}

#[tauri::command]
pub async fn list_containers(state: State<'_, AppState>, account_id: String) -> Result<Vec<String>, CommandError> {
    let client = state.client(&account_id).await?;
    let result = client.list_roots().await;
    storage_result(&state, &account_id, result).await
}

/// Map a storage result; on auth failure drop the cached client so the next
/// call (after sign-in) rebuilds it.
async fn storage_result<T>(state: &AppState, account_id: &str, result: Result<T, StorageError>) -> Result<T, CommandError> {
    match result {
        Ok(v) => Ok(v),
        Err(e) => {
            let err = CommandError::storage(e);
            if err.code == "sign_in_required" {
                state.drop_client(account_id);
            }
            Err(err)
        }
    }
}

/// One page of a virtual folder (`prefix` empty = container root).
#[tauri::command]
pub async fn list_folder(
    state: State<'_, AppState>,
    account_id: String,
    container: String,
    prefix: String,
    marker: Option<String>,
    include_deleted: Option<bool>,
) -> Result<ListPage, CommandError> {
    let client = state.client(&account_id).await?;
    let result = client.list_folder(&container, &prefix, marker.as_deref(), 500, include_deleted.unwrap_or(false)).await;
    storage_result(&state, &account_id, result).await
}

/// Pages of 5000 read per folder before giving up (100,000 files).
const FOLDER_STATS_MAX_PAGES: u32 = 20;

/// File count, total size and newest change under a folder prefix.
#[tauri::command]
pub async fn folder_stats(
    state: State<'_, AppState>,
    account_id: String,
    container: String,
    prefix: String,
) -> Result<FolderStats, CommandError> {
    if prefix.is_empty() || !prefix.ends_with('/') {
        return Err(CommandError::invalid("Folder prefix must end with '/'."));
    }
    let client = state.client(&account_id).await?;
    let result = azure_blob_core::folder_stats(&*client, &container, &prefix, FOLDER_STATS_MAX_PAGES).await;
    storage_result(&state, &account_id, result).await
}
