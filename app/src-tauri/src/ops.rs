//! Tauri commands for delete / restore / permanent delete.

use azure_blob_core::ops::{self, BulkAction, BulkResult, DeletePolicy};
use serde::Deserialize;
use tauri::State;

use crate::state::{AppState, CommandError};

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Delete,
    Restore,
    Purge,
}

/// A bulk result where every item failed for want of sign-in is a sign-in
/// error (the UI then offers Sign in); anything else is returned as is.
fn bulk_outcome(result: BulkResult) -> Result<BulkResult, CommandError> {
    if !result.failed.is_empty() && result.failed.iter().all(|f| f.auth) {
        return Err(CommandError::sign_in(result.failed[0].error.clone()));
    }
    Ok(result)
}

#[tauri::command]
pub async fn get_delete_policy(state: State<'_, AppState>, account_id: String) -> Result<DeletePolicy, CommandError> {
    let client = state.client(&account_id).await?;
    Ok(ops::delete_policy(&client).await)
}

/// Apply `action` to `blobs` and everything under `folders` (prefixes).
/// Delete targets live blobs; Restore and Purge target soft-deleted blobs.
#[tauri::command]
pub async fn bulk_action(
    state: State<'_, AppState>,
    account_id: String,
    container: String,
    action: Action,
    blobs: Vec<String>,
    folders: Vec<String>,
) -> Result<BulkResult, CommandError> {
    let client = state.client(&account_id).await?;
    let action = match action {
        Action::Delete => BulkAction::Delete,
        Action::Restore => BulkAction::Restore,
        Action::Purge => {
            // Re-check here: the UI may be stale and Azure answers 409 otherwise.
            let policy = ops::delete_policy(&client).await;
            if !policy.allow_permanent_delete {
                return Err(CommandError::invalid(
                    "This account does not allow permanent delete. Soft-deleted blobs are removed by Azure when the retention period ends.",
                ));
            }
            BulkAction::Purge
        }
    };
    let result = if action == BulkAction::Delete {
        // Folder-aware: one recursive directory delete per folder on HNS accounts.
        ops::delete_selection(&client, &container, &blobs, &folders).await.map_err(CommandError::storage)?
    } else {
        let names = ops::expand_targets(&client, &container, &blobs, &folders, true)
            .await
            .map_err(CommandError::storage)?;
        ops::bulk(&client, &container, names, action).await
    };
    bulk_outcome(result)
}

#[tauri::command]
pub async fn get_blob_properties(
    state: State<'_, AppState>,
    account_id: String,
    container: String,
    name: String,
) -> Result<ops::BlobProperties, CommandError> {
    let client = state.client(&account_id).await?;
    ops::blob_properties(&client, &container, &name).await.map_err(CommandError::storage)
}

// ---------- rename / folders / containers ----------

/// Plan renaming a blob or folder prefix; reports destinations that exist.
#[tauri::command]
pub async fn plan_rename(
    state: State<'_, AppState>,
    account_id: String,
    container: String,
    from: String,
    new_name: String,
) -> Result<Vec<ops::RenameItem>, CommandError> {
    let client = state.client(&account_id).await?;
    ops::plan_rename(&client, &container, &from, &new_name).await.map_err(CommandError::op)
}

#[tauri::command]
pub async fn run_renames(
    state: State<'_, AppState>,
    account_id: String,
    container: String,
    items: Vec<ops::RenameItem>,
) -> Result<BulkResult, CommandError> {
    let client = state.client(&account_id).await?;
    bulk_outcome(ops::run_renames(&client, &container, items).await)
}

/// Plan pasting items from `src_container` into `dest_prefix` (same account).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn plan_paste(
    state: State<'_, AppState>,
    account_id: String,
    src_container: String,
    blobs: Vec<String>,
    folders: Vec<String>,
    dest_container: String,
    dest_prefix: String,
    mode: ops::PasteMode,
) -> Result<Vec<ops::RenameItem>, CommandError> {
    let client = state.client(&account_id).await?;
    ops::plan_paste(&client, &src_container, &blobs, &folders, &dest_container, &dest_prefix, mode)
        .await
        .map_err(CommandError::op)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn run_paste(
    state: State<'_, AppState>,
    account_id: String,
    src_container: String,
    dest_container: String,
    items: Vec<ops::RenameItem>,
    folders: Vec<String>,
    mode: ops::PasteMode,
) -> Result<BulkResult, CommandError> {
    let client = state.client(&account_id).await?;
    bulk_outcome(ops::run_paste(&client, &src_container, &dest_container, items, &folders, mode).await)
}

#[tauri::command]
pub async fn create_folder(
    state: State<'_, AppState>,
    account_id: String,
    container: String,
    parent: String,
    name: String,
) -> Result<String, CommandError> {
    let client = state.client(&account_id).await?;
    ops::create_folder(&client, &container, &parent, &name).await.map_err(CommandError::op)
}

#[tauri::command]
pub async fn create_container(state: State<'_, AppState>, account_id: String, name: String) -> Result<(), CommandError> {
    ops::validate_container_name(&name).map_err(CommandError::invalid)?;
    let client = state.client(&account_id).await?;
    ops::create_container(&client, &name).await.map_err(CommandError::storage)
}

#[tauri::command]
pub async fn delete_container(state: State<'_, AppState>, account_id: String, name: String) -> Result<(), CommandError> {
    let client = state.client(&account_id).await?;
    ops::delete_container(&client, &name).await.map_err(CommandError::storage)
}
