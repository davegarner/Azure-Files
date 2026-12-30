//! Tauri commands that plan transfers and control the queue.

use std::path::{Path, PathBuf};

use azure_blob_core::{
    accounts::AccountService,
    transfers::plan::{self, TransferItem},
};
use tauri::{AppHandle, State};

use crate::{
    error::CommandError,
    transfers::{Kind, TransferInfo, TransferManager},
};

#[tauri::command]
pub async fn plan_upload(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    prefix: String,
    paths: Vec<String>,
) -> Result<Vec<TransferItem>, CommandError> {
    let client = accounts.client(&account_id).await?;
    let paths = paths.into_iter().map(PathBuf::from).collect();
    Ok(plan::plan_upload(&*client, &container, prefix, paths).await?)
}

/// `blob_names` are files; `folders` are prefixes (ending in "/") downloaded
/// recursively. Paths under `dest_dir` are relative to `current_prefix`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn plan_download(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    current_prefix: String,
    blob_names: Vec<String>,
    blob_sizes: Vec<u64>,
    folders: Vec<String>,
    dest_dir: String,
) -> Result<Vec<TransferItem>, CommandError> {
    let client = accounts.client(&account_id).await?;
    let files = blob_names.into_iter().zip(blob_sizes.into_iter().chain(std::iter::repeat(0))).collect();
    Ok(plan::plan_download(&*client, &container, &current_prefix, files, &folders, Path::new(&dest_dir)).await?)
}

/// `async`: runs off the main thread (queueing a big folder emits an event
/// per file and must not freeze the window).
#[tauri::command(async)]
pub fn start_transfers(
    app: AppHandle,
    mgr: State<'_, TransferManager>,
    kind: Kind,
    account_id: String,
    container: String,
    items: Vec<TransferItem>,
) -> Vec<u64> {
    // Copies have a source as well: see `start_between_accounts`.
    if kind == Kind::Copy {
        return Vec::new();
    }
    items.iter().map(|item| mgr.enqueue(&app, kind, &account_id, &container, item)).collect()
}

/// Queue a download of an earlier version of a file; returns its id.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn save_version(
    app: AppHandle,
    mgr: State<'_, TransferManager>,
    account_id: String,
    container: String,
    name: String,
    version: String,
    size: u64,
    local_path: String,
) -> u64 {
    let item = TransferItem { blob_name: name, local_path, size, exists: false };
    mgr.enqueue_version(&app, &account_id, &container, &item, version)
}

#[tauri::command]
pub fn cancel_transfer(app: AppHandle, mgr: State<'_, TransferManager>, id: u64) {
    mgr.cancel(&app, id);
}

#[tauri::command]
pub fn pause_transfer(app: AppHandle, mgr: State<'_, TransferManager>, id: u64) {
    mgr.pause(&app, id);
}

#[tauri::command(async)]
pub fn resume_all_transfers(app: AppHandle, mgr: State<'_, TransferManager>) {
    mgr.resume_all(&app);
}

#[tauri::command]
pub fn retry_transfer(app: AppHandle, mgr: State<'_, TransferManager>, id: u64) {
    mgr.retry(app.clone(), id);
}

#[tauri::command]
pub fn clear_finished(app: AppHandle, mgr: State<'_, TransferManager>) {
    mgr.clear_finished(&app);
}

#[tauri::command(async)]
pub fn list_transfers(mgr: State<'_, TransferManager>) -> Vec<TransferInfo> {
    mgr.list()
}
