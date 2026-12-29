//! Uploading an opened file back to its blob after the user saved it.

use azure_blob_core::{accounts::AccountService, ErrorKind};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use super::watch::OpenedFiles;
use crate::{error::CommandError, transfers::TransferManager};

/// Listing times and header times are rounded differently.
const CLOCK_SLACK_MS: i64 = 1000;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveBackResult {
    /// Upload queued.
    queued: bool,
    /// Not queued: the blob changed in Azure after the copy was taken
    /// (its new last-modified time). Call again with `force` to overwrite.
    remote_changed_ms: Option<i64>,
}

/// Queue the upload of a watched file, unless the blob changed meanwhile
/// (`force` uploads anyway).
pub async fn save_back(app: &AppHandle, local_path: &str, force: bool) -> Result<SaveBackResult, CommandError> {
    let (blob, remote_ms) = app
        .state::<OpenedFiles>()
        .origin(local_path)
        .ok_or_else(|| CommandError::invalid("This file is no longer being watched; open it again from the app."))?;
    let size = std::fs::metadata(local_path)
        .map_err(|e| CommandError::invalid(format!("Can't read {local_path}: {e}")))?
        .len();

    if !force {
        let client = app.state::<AccountService>().client(&blob.account_id).await?;
        match client.properties(&blob.container, &blob.blob_name).await {
            Ok(p) => {
                if let (Some(now), Some(then)) = (p.last_modified_ms, remote_ms) {
                    if now > then + CLOCK_SLACK_MS {
                        return Ok(SaveBackResult { queued: false, remote_changed_ms: Some(now) });
                    }
                }
            }
            // Deleted remotely meanwhile: uploading recreates it.
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }

    app.state::<TransferManager>().queue_upload(app, &blob, local_path, size);
    Ok(SaveBackResult { queued: true, remote_changed_ms: None })
}
