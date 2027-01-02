//! Tauri commands for adding, signing in to and removing accounts.

use azure_blob_core::{
    accounts::{connect, Account, AccountService, AuthConfig, NewS3Account, Provider},
    backends::graph::Site,
};
use serde::Serialize;
use tauri::State;

use crate::error::CommandError;

/// An account as the UI sees it.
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
            AuthConfig::None => ("none", None, None),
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

#[tauri::command]
pub fn list_accounts(accounts: State<'_, AccountService>) -> Vec<AccountView> {
    accounts.accounts().iter().map(AccountView::from).collect()
}

#[tauri::command]
pub async fn add_connection_string_account(
    accounts: State<'_, AccountService>,
    display_name: String,
    connection_string: String,
) -> Result<AccountView, CommandError> {
    let account = accounts.add_connection_string(&display_name, &connection_string).await?;
    Ok(AccountView::from(&account))
}

#[tauri::command]
pub async fn add_entra_account(
    accounts: State<'_, AccountService>,
    display_name: String,
    account_name: String,
    tenant_id: String,
    client_id: String,
) -> Result<AccountView, CommandError> {
    let account = accounts.add_entra(&display_name, &account_name, &tenant_id, &client_id).await?;
    Ok(AccountView::from(&account))
}

#[tauri::command]
pub async fn add_s3_account(
    accounts: State<'_, AccountService>,
    display_name: String,
    access_key_id: String,
    secret_access_key: String,
    region: String,
    endpoint: Option<String>,
    bucket: Option<String>,
) -> Result<AccountView, CommandError> {
    let new = NewS3Account { display_name, access_key_id, secret_access_key, region, endpoint, bucket };
    let account = accounts.add_s3(new).await?;
    Ok(AccountView::from(&account))
}

#[tauri::command]
pub async fn add_onedrive_account(
    accounts: State<'_, AccountService>,
    display_name: String,
    tenant_id: String,
    client_id: String,
) -> Result<AccountView, CommandError> {
    let account = accounts.add_onedrive(&display_name, &tenant_id, &client_id).await?;
    Ok(AccountView::from(&account))
}

/// Sign in to SharePoint, or go on with the sign-in of account `reuse`;
/// returns the sites the user follows.
#[tauri::command]
pub async fn open_sharepoint(
    accounts: State<'_, AccountService>,
    tenant_id: String,
    client_id: String,
    reuse: Option<String>,
) -> Result<Vec<Site>, CommandError> {
    Ok(accounts.open_sharepoint(&tenant_id, &client_id, reuse.as_deref()).await?)
}

#[tauri::command]
pub async fn find_sharepoint_sites(accounts: State<'_, AccountService>, query: String) -> Result<Vec<Site>, CommandError> {
    Ok(accounts.find_sites(&query).await?)
}

#[tauri::command]
pub async fn add_sharepoint_account(
    accounts: State<'_, AccountService>,
    display_name: String,
    site: Site,
) -> Result<AccountView, CommandError> {
    let account = accounts.add_sharepoint(&display_name, site).await?;
    Ok(AccountView::from(&account))
}

#[tauri::command]
pub fn cancel_sign_in(accounts: State<'_, AccountService>) {
    accounts.cancel_sign_in();
}

/// Link an administrator opens to approve the app for their organization.
#[tauri::command]
pub fn admin_approval_link(sharepoint: bool) -> String {
    connect::admin_approval_link(if sharepoint { Provider::SharePoint } else { Provider::OneDrive })
}

#[tauri::command]
pub async fn sign_in(accounts: State<'_, AccountService>, account_id: String) -> Result<(), CommandError> {
    Ok(accounts.sign_in(&account_id).await?)
}

#[tauri::command]
pub async fn remove_account(accounts: State<'_, AccountService>, account_id: String) -> Result<(), CommandError> {
    Ok(accounts.remove(&account_id)?)
}
