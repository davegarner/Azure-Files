//! Tauri commands that compare two folders.

use std::sync::Mutex;

use azure_blob_core::{
    accounts::AccountService,
    compare::{compare, Comparison, Folder},
    storage::CancelToken,
};
use serde::Deserialize;
use tauri::{AppHandle, Emitter, State};

use crate::error::CommandError;

/// How many files were found so far.
const PROGRESS_EVENT: &str = "compare-progress";

/// The comparison under way; there is one at a time.
#[derive(Default)]
pub struct CurrentCompare(Mutex<CancelToken>);

impl CurrentCompare {
    fn replace(&self) -> CancelToken {
        let new = CancelToken::new();
        std::mem::replace(&mut *self.0.lock().expect("compare lock"), new.clone()).cancel();
        new
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderArg {
    account_id: String,
    container: String,
    prefix: String,
}

/// What `source` has that `dest` lacks, and the other way round. `None` when
/// it was stopped, by `stop_compare` or by a newer comparison.
#[tauri::command]
pub async fn compare_folders(
    app: AppHandle,
    accounts: State<'_, AccountService>,
    current: State<'_, CurrentCompare>,
    source: FolderArg,
    dest: FolderArg,
) -> Result<Option<Comparison>, CommandError> {
    let cancel = current.replace();
    let (from, to) = (accounts.client(&source.account_id).await?, accounts.client(&dest.account_id).await?);
    let found = |n: usize| {
        let _ = app.emit(PROGRESS_EVENT, n);
    };
    let same_account = source.account_id == dest.account_id;
    let source = Folder { storage: &*from, container: &source.container, prefix: &source.prefix };
    let dest = Folder { storage: &*to, container: &dest.container, prefix: &dest.prefix };
    Ok(compare(source, dest, same_account, &found, &cancel).await?)
}

#[tauri::command]
pub fn stop_compare(current: State<'_, CurrentCompare>) {
    current.replace();
}
