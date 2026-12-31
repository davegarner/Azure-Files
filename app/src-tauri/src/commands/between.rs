//! Tauri commands that copy and move files between accounts, and copy them
//! between an account and this computer.

use azure_blob_core::{
    accounts::AccountService,
    ops::PasteMode,
    transfers::between::{self, BetweenItem, Route, Side},
};
use tauri::{AppHandle, State};

use crate::{
    error::CommandError,
    transfers::{CopySource, Kind, TransferManager},
};

/// Plan copying items of one account into `dest_prefix` of another.
/// `blob_sizes` goes with `blob_names`; `folders` are prefixes ending in "/".
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn plan_between_accounts(
    accounts: State<'_, AccountService>,
    src_account_id: String,
    src_container: String,
    blob_names: Vec<String>,
    blob_sizes: Vec<u64>,
    folders: Vec<String>,
    dest_account_id: String,
    dest_container: String,
    dest_prefix: String,
) -> Result<Vec<BetweenItem>, CommandError> {
    let src = accounts.client(&src_account_id).await?;
    let dest = accounts.client(&dest_account_id).await?;
    let files = blob_names.into_iter().zip(blob_sizes.into_iter().chain(std::iter::repeat(0))).collect();
    let src = Side { storage: &*src, container: &src_container };
    let dest = Side { storage: &*dest, container: &dest_container };
    Ok(between::plan_between(src, files, &folders, dest, &dest_prefix).await?)
}

/// Queue planned copies as transfers: all of them, or none if one is refused.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn start_between_accounts(
    app: AppHandle,
    accounts: State<'_, AccountService>,
    mgr: State<'_, TransferManager>,
    src_account_id: String,
    src_container: String,
    dest_account_id: String,
    dest_container: String,
    items: Vec<BetweenItem>,
    mode: PasteMode,
) -> Result<Vec<u64>, CommandError> {
    let (from, to) = (accounts.client(&src_account_id).await?, accounts.client(&dest_account_id).await?);
    let src = Side { storage: &*from, container: &src_container };
    let dest = Side { storage: &*to, container: &dest_container };
    let routes = items.into_iter().map(|item| between::route(src, dest, item, mode)).collect::<Result<Vec<_>, _>>()?;
    let queue = |route| match route {
        Route::Upload(item) => mgr.enqueue(&app, Kind::Upload, &dest_account_id, &dest_container, &item),
        Route::Download(item) => mgr.enqueue(&app, Kind::Download, &src_account_id, &src_container, &item),
        Route::Through(item) => {
            let source = CopySource {
                account_id: src_account_id.clone(),
                container: src_container.clone(),
                blob_name: item.from,
                remove: mode == PasteMode::Move,
            };
            mgr.enqueue_copy(&app, source, &dest_account_id, &dest_container, item.to, item.size)
        }
    };
    Ok(routes.into_iter().map(queue).collect())
}
