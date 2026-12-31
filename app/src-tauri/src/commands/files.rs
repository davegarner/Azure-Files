//! Tauri commands for blobs opened, previewed, dragged out and saved back.

use serde::Deserialize;
use tauri::{AppHandle, Window};

use crate::{
    error::CommandError,
    files::{
        cache::{self, ListedBlob, OpenResult},
        drag_out::{self, DragOutResult},
        save_back::{self, SaveBackResult},
        viewer::Show,
        BlobRef,
    },
};

/// Open a blob with its default app (or `with_app`): opens the cached copy
/// when current, otherwise queues a download that opens it on completion.
#[tauri::command]
pub async fn open_blob(
    app: AppHandle,
    account_id: String,
    container: String,
    blob_name: String,
    size: u64,
    last_modified_ms: Option<i64>,
    with_app: Option<String>,
) -> Result<OpenResult, CommandError> {
    let blob = BlobRef { account_id, container, blob_name };
    cache::fetch(&app, &ListedBlob { blob, size, last_modified_ms }, Some(Show::Open(with_app))).await
}

/// Quick Look preview (macOS); like Open, via the cache.
#[tauri::command]
pub async fn quick_look_blob(
    app: AppHandle,
    account_id: String,
    container: String,
    blob_name: String,
    size: u64,
    last_modified_ms: Option<i64>,
) -> Result<OpenResult, CommandError> {
    let blob = BlobRef { account_id, container, blob_name };
    cache::fetch(&app, &ListedBlob { blob, size, last_modified_ms }, Some(Show::QuickLook)).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DragBlob {
    name: String,
    size: u64,
    last_modified_ms: Option<i64>,
}

#[tauri::command]
pub async fn drag_out(
    app: AppHandle,
    window: Window,
    account_id: String,
    container: String,
    blobs: Vec<DragBlob>,
) -> Result<DragOutResult, CommandError> {
    let blobs = blobs
        .into_iter()
        .map(|b| ListedBlob {
            blob: BlobRef { account_id: account_id.clone(), container: container.clone(), blob_name: b.name },
            size: b.size,
            last_modified_ms: b.last_modified_ms,
        })
        .collect();
    drag_out::start(app, window, blobs).await
}

/// Upload a watched file back to its blob.
#[tauri::command]
pub async fn save_back(app: AppHandle, local_path: String, force: bool) -> Result<SaveBackResult, CommandError> {
    save_back::save_back(&app, &local_path, force).await
}
