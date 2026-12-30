//! Tauri commands that read: containers, folders, search, totals, properties,
//! previews, versions.

use azure_blob_core::{
    accounts::AccountService,
    search::{self, SearchPage},
    storage::{BlobProperties, DeletePolicy, Features, FileVersion},
    transfers::read_start,
    FolderStats, ListPage,
};
use tauri::{ipc::Response, State};

use crate::error::CommandError;

/// Entries per page of a folder listing.
const PAGE_SIZE: u32 = 500;
/// Pages of 5000 read per folder before giving up (100,000 files).
const FOLDER_STATS_MAX_PAGES: u32 = 20;
/// Most a preview may hold in memory, whatever the UI asks for.
const PREVIEW_MAX_BYTES: usize = 100 * 1024 * 1024;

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

/// Search the next page of names under `prefix`; the UI asks again with
/// `next_marker` until it is null or the user stops.
#[tauri::command]
pub async fn search_page(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    prefix: String,
    query: String,
    marker: Option<String>,
) -> Result<SearchPage, CommandError> {
    if query.trim().is_empty() {
        return Err(CommandError::invalid("Type something to search for."));
    }
    let client = accounts.client(&account_id).await?;
    let page = search::search_page(&*client, &container, &prefix, &query, marker.as_deref()).await;
    Ok(accounts.checked(&account_id, page)?)
}

/// The first `max_bytes` of a file, as raw bytes (an ArrayBuffer in the UI).
#[tauri::command]
pub async fn read_blob_start(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    name: String,
    max_bytes: usize,
) -> Result<Response, CommandError> {
    let client = accounts.client(&account_id).await?;
    let data = read_start(&*client, &container, &name, max_bytes.min(PREVIEW_MAX_BYTES)).await?;
    Ok(Response::new(data))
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

/// Which optional abilities the account has (share links, tiers, versions).
#[tauri::command]
pub async fn get_features(accounts: State<'_, AccountService>, account_id: String) -> Result<Features, CommandError> {
    Ok(accounts.client(&account_id).await?.features())
}

/// The versions kept of a file, newest first.
#[tauri::command]
pub async fn list_versions(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    name: String,
) -> Result<Vec<FileVersion>, CommandError> {
    let client = accounts.client(&account_id).await?;
    Ok(client.list_versions(&container, &name).await?)
}
