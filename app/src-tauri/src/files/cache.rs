//! Local copies of opened blobs: downloaded when missing or out of date, kept
//! when they hold edits that were not uploaded.

use std::{path::Path, time::Duration};

use azure_blob_core::{
    accounts::{AccountService, LOCAL_ACCOUNT_ID},
    transfers::plan::local_path_for,
};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use super::{settings::SettingsState, viewer::Show, watch::OpenedFiles, BlobRef};
use crate::{
    error::CommandError,
    transfers::{FollowUp, TransferManager},
};

/// A blob as it was listed.
pub struct ListedBlob {
    pub blob: BlobRef,
    pub size: u64,
    pub last_modified_ms: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenResult {
    pub local_path: String,
    /// True when a download was queued; the file opens when it completes.
    pub downloading: bool,
    /// Opened the local copy because it has edits not uploaded yet, although
    /// the blob in Azure is newer.
    local_changes: bool,
}

/// The cached copy is current if it was written after the blob last changed.
/// Size is not compared: a copy edited locally (and not yet uploaded) is
/// kept rather than downloaded over.
fn cache_is_fresh(local: &std::path::Path, last_modified_ms: Option<i64>) -> bool {
    let (Ok(meta), Some(ms)) = (std::fs::metadata(local), last_modified_ms) else { return false };
    let Ok(written) = meta.modified() else { return false };
    let blob_changed = std::time::UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap_or(0));
    meta.is_file() && written >= blob_changed
}

/// Where a blob's cached copy lives: <cache root>/<account>/<container>/<blob path>.
fn cache_path(app: &AppHandle, blob: &BlobRef) -> Result<String, CommandError> {
    let account = app.state::<AccountService>().account(&blob.account_id)?;
    let base = app.state::<SettingsState>().cache_root().join(&account.account_name).join(&blob.container);
    let local = local_path_for(&base, &blob.blob_name, "")?;
    Ok(local.to_string_lossy().into_owned())
}

/// Use the cached copy when current, otherwise download it first; then `show`
/// it (when Some). Opened copies are watched; saving one offers to upload it
/// back. A file of this computer is shown where it is.
pub async fn fetch(app: &AppHandle, listed: &ListedBlob, show: Option<Show>) -> Result<OpenResult, CommandError> {
    let ListedBlob { blob, size, last_modified_ms } = listed;
    if blob.account_id == LOCAL_ACCOUNT_ID {
        return show_in_place(app, blob, show).await;
    }
    let remote_ms = *last_modified_ms;
    let local = cache_path(app, blob)?;
    let mgr = app.state::<TransferManager>();
    let opened = app.state::<OpenedFiles>();
    let follow_up = show.clone().map(|show| FollowUp { show, remote_ms });

    if mgr.join_download(&local, follow_up.as_ref()) {
        return Ok(OpenResult { local_path: local, downloading: true, local_changes: false });
    }

    let fresh = cache_is_fresh(Path::new(&local), remote_ms);
    // Newer in Azure, but the copy has edits not uploaded: never overwrite them.
    let local_changes = !fresh && opened.is_dirty(&local);
    if fresh || local_changes {
        if let Some(show) = &show {
            if matches!(show, Show::Open(_)) {
                opened.track(&local, blob, remote_ms, false);
            }
            show.run(&local).map_err(|e| CommandError::internal(format!("Couldn't open {local}: {e}")))?;
        }
        return Ok(OpenResult { local_path: local, downloading: false, local_changes });
    }

    mgr.join_or_queue_download(app, blob, &local, *size, follow_up);
    Ok(OpenResult { local_path: local, downloading: true, local_changes: false })
}

/// Nothing to download, and saving it needs no upload.
async fn show_in_place(app: &AppHandle, blob: &BlobRef, show: Option<Show>) -> Result<OpenResult, CommandError> {
    let disk = app.state::<AccountService>().client(&blob.account_id).await?;
    let path = disk.local_path(&blob.container, &blob.blob_name)?.ok_or_else(|| CommandError::internal("not a file of this computer"))?;
    if !path.is_file() {
        return Err(CommandError::invalid(format!("{} doesn't exist any more", path.display())));
    }
    let local_path = path.into_os_string().into_string().map_err(|_| CommandError::invalid("this path is not valid text"))?;
    if let Some(show) = show {
        show.run(&local_path).map_err(|e| CommandError::internal(format!("Couldn't open {local_path}: {e}")))?;
    }
    Ok(OpenResult { local_path, downloading: false, local_changes: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_fresh_when_written_after_the_blob_changed() {
        let file = std::env::temp_dir().join(format!("abc-cache-test-{}", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        assert!(cache_is_fresh(&file, Some(0)));
        assert!(!cache_is_fresh(&file, Some(i64::from(u32::MAX) * 1000)), "blob changed later");
        assert!(!cache_is_fresh(&file, None), "unknown blob time");
        std::fs::remove_file(&file).unwrap();
        assert!(!cache_is_fresh(&file, Some(0)), "no copy");
    }
}
