//! Tauri commands that work out a one-way sync. The transfers it asks for are
//! queued with `start_transfers`.

use std::path::PathBuf;

use azure_blob_core::{
    accounts::AccountService,
    compare::Folder,
    sync::{plan, Direction, Plan},
};
use tauri::{AppHandle, Emitter, State};

use super::{compare::FolderArg, current::Current};
use crate::error::CommandError;

/// How many files were found so far.
const PROGRESS_EVENT: &str = "sync-progress";

pub struct Planning;

/// What to transfer between `local_dir` and `folder`. Changes nothing. `None`
/// when it was stopped, by `stop_sync` or by a newer plan.
#[tauri::command]
pub async fn plan_sync(
    app: AppHandle,
    accounts: State<'_, AccountService>,
    current: State<'_, Current<Planning>>,
    local_dir: String,
    folder: FolderArg,
    direction: Direction,
) -> Result<Option<Plan>, CommandError> {
    let cancel = current.replace();
    let storage = accounts.client(&folder.account_id).await?;
    let found = |n: usize| {
        let _ = app.emit(PROGRESS_EVENT, n);
    };
    let remote = Folder { storage: &*storage, container: &folder.container, prefix: &folder.prefix };
    Ok(plan(PathBuf::from(local_dir), remote, direction, &found, &cancel).await?)
}

#[tauri::command]
pub fn stop_sync(current: State<'_, Current<Planning>>) {
    current.replace();
}
