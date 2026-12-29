//! Tauri commands that read: containers, folders, totals, properties.

use azure_blob_core::{
    accounts::AccountService,
    storage::{BlobProperties, DeletePolicy},
    FolderStats, ListPage,
};
use tauri::State;

use crate::error::CommandError;

/// Entries per page of a folder listing.
const PAGE_SIZE: u32 = 500;
/// Pages of 5000 read per folder before giving up (100,000 files).
const FOLDER_STATS_MAX_PAGES: u32 = 20;

#[tauri::command]
pub async fn list_containers(accounts: State<'_, AccountService>, account_id: String) -> Result<Vec<String>, CommandError> {
    let client = accounts.client(&account_id).await?;
    Ok(accounts.checked(&account_id, client.list_roots().await)?)
}

/// One page of a virtual folder (`prefix` empty = container root).
#[tauri::command]
pub async fn list_folder(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    prefix: String,
    marker: Option<String>,
    include_deleted: Option<bool>,
) -> Result<ListPage, CommandError> {
    let client = accounts.client(&account_id).await?;
    let deleted = include_deleted.unwrap_or(false);
    let page = client.list_folder(&container, &prefix, marker.as_deref(), PAGE_SIZE, deleted).await;
    Ok(accounts.checked(&account_id, page)?)
}

/// File count, total size and newest change under a folder prefix.
#[tauri::command]
pub async fn folder_stats(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    prefix: String,
) -> Result<FolderStats, CommandError> {
    if prefix.is_empty() || !prefix.ends_with('/') {
        return Err(CommandError::invalid("Folder prefix must end with '/'."));
    }
    let client = accounts.client(&account_id).await?;
    let stats = azure_blob_core::folder_stats(&*client, &container, &prefix, FOLDER_STATS_MAX_PAGES).await;
    Ok(accounts.checked(&account_id, stats)?)
}

#[tauri::command]
pub async fn get_blob_properties(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    name: String,
) -> Result<BlobProperties, CommandError> {
    let client = accounts.client(&account_id).await?;
    Ok(client.properties(&container, &name).await?)
}

#[tauri::command]
pub async fn get_delete_policy(accounts: State<'_, AccountService>, account_id: String) -> Result<DeletePolicy, CommandError> {
    let client = accounts.client(&account_id).await?;
    Ok(client.delete_policy().await)
}
