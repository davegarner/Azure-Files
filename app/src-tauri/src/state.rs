//! App state and Tauri commands for account management and listing.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use azure_blob_core::{
    accounts::{new_account_id, Account, AccountStore, AuthConfig},
    list_container_names,
    secrets::{self, SecretKind},
    client_from_conn_string, client_from_entra, AccountClient, AzureError, AzureErrorKind, FolderStats, ListPage,
    ConnectionString, EntraConfig, EntraCredential,
};
use serde::Serialize;
use tauri::State;

/// A client being built (or built) for one account; building it may refresh
/// an Entra token, so each account builds alone without blocking others.
type ClientCell = Arc<tokio::sync::OnceCell<Arc<AccountClient>>>;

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
    pub(crate) async fn client(&self, account_id: &str) -> Result<Arc<AccountClient>, CommandError> {
        let account = self.account(account_id)?;
        client_for(self, &account).await
    }

    fn client_cell(&self, account_id: &str) -> ClientCell {
        self.clients.lock().expect("clients lock").entry(account_id.to_string()).or_default().clone()
    }

    /// Use `client` for the account from now on (after sign-in / add).
    fn set_client(&self, account_id: &str, client: Arc<AccountClient>) {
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
    pub(crate) fn storage(e: AzureError) -> Self {
        if *e.kind() == AzureErrorKind::Credential {
            return Self::sign_in(e.to_string());
        }
        Self { code: "storage", message: e.to_string() }
    }
    /// Invalid requests keep their message; Azure failures are mapped like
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
        };
        Self {
            id: a.id.clone(),
            display_name: a.display_name.clone(),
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

async fn interactive_sign_in(tenant_id: &str, client_id: &str) -> Result<EntraCredential, CommandError> {
    let cfg = EntraConfig { tenant_id: tenant_id.to_string(), client_id: client_id.to_string() };
    EntraCredential::sign_in_interactive(cfg, |url| {
        tauri_plugin_opener::open_url(url.as_str(), None::<&str>).map_err(std::io::Error::other)
    })
    .await
    .map_err(|e| CommandError::sign_in(e.to_string()))
}

fn entra_client(endpoint: &str, cred: EntraCredential) -> Result<Arc<AccountClient>, CommandError> {
    let url = url::Url::parse(endpoint).map_err(CommandError::internal)?;
    client_from_entra(url, Arc::new(cred)).map(Arc::new).map_err(CommandError::storage)
}

/// Cached client, or build one from stored secrets. Concurrent callers for
/// the same account share one build; a failed build is retried next call.
pub(crate) async fn client_for(state: &AppState, account: &Account) -> Result<Arc<AccountClient>, CommandError> {
    state.client_cell(&account.id).get_or_try_init(|| build_client(account)).await.cloned()
}

async fn build_client(account: &Account) -> Result<Arc<AccountClient>, CommandError> {
    let client = match &account.auth {
        AuthConfig::ConnectionString => {
            let secret = secrets::get(&account.id, SecretKind::ConnectionString)
                .map_err(CommandError::internal)?
                .ok_or_else(|| CommandError::internal("connection string missing from keychain; remove and re-add the account"))?;
            let cs = ConnectionString::parse(&secret).map_err(CommandError::internal)?;
            Arc::new(client_from_conn_string(&cs).map_err(CommandError::storage)?)
        }
        AuthConfig::Entra { tenant_id, client_id } => {
            let rt = secrets::get(&account.id, SecretKind::RefreshToken)
                .map_err(CommandError::internal)?
                .ok_or_else(|| CommandError::sign_in("not signed in"))?;
            let cfg = EntraConfig { tenant_id: tenant_id.clone(), client_id: client_id.clone() };
            let cred = EntraCredential::from_refresh_token(cfg, &rt)
                .await
                .map_err(|e| CommandError::sign_in(format!("session expired: {e}")))?;
            secrets::set(&account.id, SecretKind::RefreshToken, &cred.refresh_token().await)
                .map_err(CommandError::internal)?;
            entra_client(&account.blob_endpoint, cred.with_refresh_listener(refresh_saver(account.id.clone())))?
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
    let client = Arc::new(client_from_conn_string(&cs).map_err(CommandError::storage)?);
    // Prove the credentials work before saving anything.
    list_container_names(&client).await.map_err(CommandError::storage)?;

    let account = Account {
        id: new_account_id(),
        display_name,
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

    let cred = interactive_sign_in(&tenant_id, &client_id).await?;
    let refresh_token = cred.refresh_token().await;
    let account = Account {
        id: new_account_id(),
        display_name,
        account_name: account_name.clone(),
        blob_endpoint: entra_endpoint(&account_name),
        auth: AuthConfig::Entra { tenant_id, client_id },
    };
    let client = entra_client(&account.blob_endpoint, cred.with_refresh_listener(refresh_saver(account.id.clone())))?;
    // Prove access (RBAC data role) before saving anything.
    list_container_names(&client).await.map_err(CommandError::storage)?;

    persist_new(&state, &account, SecretKind::RefreshToken, &refresh_token)?;
    state.set_client(&account.id, client);
    Ok(AccountView::from(&account))
}

/// Re-run interactive sign-in for an existing Entra account.
#[tauri::command]
pub async fn sign_in(state: State<'_, AppState>, account_id: String) -> Result<(), CommandError> {
    let account = state.account(&account_id)?;
    let AuthConfig::Entra { tenant_id, client_id } = &account.auth else {
        return Err(CommandError::invalid("account does not use Entra sign-in"));
    };
    let cred = interactive_sign_in(tenant_id, client_id).await?;
    secrets::set(&account.id, SecretKind::RefreshToken, &cred.refresh_token().await).map_err(CommandError::internal)?;
    let client = entra_client(&account.blob_endpoint, cred.with_refresh_listener(refresh_saver(account.id.clone())))?;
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
    let result = list_container_names(&client).await;
    storage_result(&state, &account_id, result).await
}

/// Map a storage result; on auth failure drop the cached client so the next
/// call (after sign-in) rebuilds it.
async fn storage_result<T>(state: &AppState, account_id: &str, result: Result<T, AzureError>) -> Result<T, CommandError> {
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
    let result = azure_blob_core::list_folder(
        &client,
        &container,
        &prefix,
        marker.as_deref(),
        500,
        include_deleted.unwrap_or(false),
    )
    .await;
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
    let result = azure_blob_core::folder_stats(&client, &container, &prefix, FOLDER_STATS_MAX_PAGES).await;
    storage_result(&state, &account_id, result).await
}
