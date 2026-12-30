//! Tauri commands that change files, folders and containers: delete, restore,
//! permanent delete, rename, paste, create, share, tiers, versions.

use std::time::Duration;

use azure_blob_core::{
    accounts::AccountService,
    ops::{self, BulkAction, BulkResult},
    storage::{LinkRequest, ShareLink},
};
use serde::Deserialize;
use tauri::State;

use crate::error::CommandError;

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

/// Apply `action` to `blobs` and everything under `folders` (prefixes).
/// Delete targets live blobs; Restore and Purge target soft-deleted blobs.
#[tauri::command]
pub async fn bulk_action(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    action: Action,
    blobs: Vec<String>,
    folders: Vec<String>,
) -> Result<BulkResult, CommandError> {
    let client = accounts.client(&account_id).await?;
    let action = match action {
        Action::Delete => BulkAction::Delete,
        Action::Restore => BulkAction::Restore,
        Action::Purge => {
            // Re-check here: the UI may be stale and Azure answers 409 otherwise.
            let policy = client.delete_policy().await;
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
        ops::delete_selection(&*client, &container, &blobs, &folders).await?
    } else {
        let names = ops::expand_targets(&*client, &container, &blobs, &folders, true).await?;
        ops::bulk(&*client, &container, names, action).await
    };
    bulk_outcome(result)
}

// ---------- share / tiers / versions ----------

/// A link others can read `name` with (a folder if it ends in "/").
#[tauri::command]
pub async fn share_link(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    name: String,
    lifetime_secs: u64,
    organization: bool,
) -> Result<ShareLink, CommandError> {
    let client = accounts.client(&account_id).await?;
    let request = LinkRequest { lifetime: Duration::from_secs(lifetime_secs), organization };
    Ok(ops::share_link(&*client, &container, &name, &request).await?)
}

/// Move `blobs` and everything under `folders` to another access tier.
#[tauri::command]
pub async fn set_tier(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    blobs: Vec<String>,
    folders: Vec<String>,
    tier: String,
) -> Result<BulkResult, CommandError> {
    let client = accounts.client(&account_id).await?;
    bulk_outcome(ops::set_tier(&*client, &container, &blobs, &folders, &tier).await?)
}

/// Make an earlier version the current one; what is current is kept.
#[tauri::command]
pub async fn restore_version(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    name: String,
    version: String,
) -> Result<(), CommandError> {
    let client = accounts.client(&account_id).await?;
    Ok(client.restore_version(&container, &name, &version).await?)
}

// ---------- rename / folders / containers ----------

/// Plan renaming a blob or folder prefix; reports destinations that exist.
#[tauri::command]
pub async fn plan_rename(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    from: String,
    new_name: String,
) -> Result<Vec<ops::RenameItem>, CommandError> {
    let client = accounts.client(&account_id).await?;
    Ok(ops::plan_rename(&*client, &container, &from, &new_name).await?)
}

#[tauri::command]
pub async fn run_renames(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    items: Vec<ops::RenameItem>,
) -> Result<BulkResult, CommandError> {
    let client = accounts.client(&account_id).await?;
    bulk_outcome(ops::run_renames(&*client, &container, items).await)
}

/// Plan pasting items from `src_container` into `dest_prefix` (same account).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn plan_paste(
    accounts: State<'_, AccountService>,
    account_id: String,
    src_container: String,
    blobs: Vec<String>,
    folders: Vec<String>,
    dest_container: String,
    dest_prefix: String,
    mode: ops::PasteMode,
) -> Result<Vec<ops::RenameItem>, CommandError> {
    let client = accounts.client(&account_id).await?;
    Ok(ops::plan_paste(&*client, &src_container, &blobs, &folders, &dest_container, &dest_prefix, mode).await?)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn run_paste(
    accounts: State<'_, AccountService>,
    account_id: String,
    src_container: String,
    dest_container: String,
    items: Vec<ops::RenameItem>,
    folders: Vec<String>,
    mode: ops::PasteMode,
) -> Result<BulkResult, CommandError> {
    let client = accounts.client(&account_id).await?;
    bulk_outcome(ops::run_paste(&*client, &src_container, &dest_container, items, &folders, mode).await)
}

#[tauri::command]
pub async fn create_folder(
    accounts: State<'_, AccountService>,
    account_id: String,
    container: String,
    parent: String,
    name: String,
) -> Result<String, CommandError> {
    let client = accounts.client(&account_id).await?;
    Ok(ops::create_folder(&*client, &container, &parent, &name).await?)
}

#[tauri::command]
pub async fn create_container(accounts: State<'_, AccountService>, account_id: String, name: String) -> Result<(), CommandError> {
    Ok(accounts.create_root(&account_id, &name).await?)
}

#[tauri::command]
pub async fn delete_container(accounts: State<'_, AccountService>, account_id: String, name: String) -> Result<(), CommandError> {
    let client = accounts.client(&account_id).await?;
    Ok(client.delete_root(&name).await?)
}
