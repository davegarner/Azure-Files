//! Tauri commands that tell what takes up the space in a folder.

use azure_blob_core::{
    accounts::AccountService,
    usage::{usage, Total, Usage},
};
use tauri::{AppHandle, Emitter, State};

use super::current::Current;
use crate::error::CommandError;

/// The total so far.
const PROGRESS_EVENT: &str = "usage-progress";

pub struct Counting;

/// What is below `prefix` (empty for the whole container). When stopped, by
/// `stop_usage` or by a newer request, what was counted until then.
#[tauri::command]
pub async fn folder_usage(
    app: AppHandle,
    accounts: State<'_, AccountService>,
    current: State<'_, Current<Counting>>,
    account_id: String,
    container: String,
    prefix: String,
) -> Result<Usage, CommandError> {
    if !prefix.is_empty() && !prefix.ends_with('/') {
        return Err(CommandError::invalid("Folder prefix must end with '/'."));
    }
    let cancel = current.replace();
    let client = accounts.client(&account_id).await?;
    let found = |total: Total| {
        let _ = app.emit(PROGRESS_EVENT, total);
    };
    Ok(accounts.checked(&account_id, usage(&*client, &container, &prefix, &found, &cancel).await)?)
}

#[tauri::command]
pub fn stop_usage(current: State<'_, Current<Counting>>) {
    current.replace();
}
