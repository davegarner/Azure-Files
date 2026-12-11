//! Tauri commands for delete / restore / permanent delete.

use azure_blob_core::ops::{self, BulkAction, BulkResult, DeletePolicy};
use serde::Deserialize;
use tauri::State;

use crate::state::{client_for, AppState, CommandError};

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Delete,
    Restore,
    Purge,
}

#[tauri::command]
pub async fn get_delete_policy(state: State<'_, AppState>, account_id: String) -> Result<DeletePolicy, CommandError> {
    let account = state.account(&account_id)?;
    let client = client_for(&state, &account).await?;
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
    let account = state.account(&account_id)?;
    let client = client_for(&state, &account).await?;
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
    let names = ops::expand_targets(&client, &container, &blobs, &folders, action != BulkAction::Delete)
        .await
        .map_err(CommandError::storage)?;
    let result = ops::bulk(&client, &container, names, action).await;
    if !result.failed.is_empty() && result.failed.iter().all(|f| f.auth) {
        return Err(CommandError::sign_in(result.failed[0].error.clone()));
    }
    Ok(result)
}
