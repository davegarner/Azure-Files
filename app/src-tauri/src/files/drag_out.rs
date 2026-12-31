//! Dragging blobs out to Finder / Explorer as real files.

use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Window};

use super::cache::{self, ListedBlob};
use crate::error::CommandError;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DragOutResult {
    /// The OS drag started (all files were cached and current).
    started: bool,
    /// Files queued for download; drag again once they finish.
    downloading: usize,
}

pub const DRAG_ENDED_EVENT: &str = "drag-out-ended";

/// Start a native drag of the blobs' cached copies. Files not cached yet are
/// downloaded instead (a drag has to hand over files that already exist).
pub async fn start(app: AppHandle, window: Window, blobs: Vec<ListedBlob>) -> Result<DragOutResult, CommandError> {
    let mut paths = Vec::with_capacity(blobs.len());
    let mut downloading = 0;
    for b in &blobs {
        let r = cache::fetch(&app, b, None).await?;
        if r.downloading {
            downloading += 1;
        } else {
            paths.push(PathBuf::from(r.local_path));
        }
    }
    if downloading > 0 || paths.is_empty() {
        return Ok(DragOutResult { started: false, downloading });
    }

    // AppKit / OLE drags must start on the main thread. On Windows the call
    // blocks until the drop, so wait on a oneshot rather than a thread.
    let (tx, rx) = tokio::sync::oneshot::channel();
    let ended = app.clone();
    app.run_on_main_thread(move || {
        let r = drag::start_drag(
            &window,
            drag::DragItem::Files(paths),
            drag::Image::Raw(include_bytes!("../../icons/64x64.png").to_vec()),
            move |_result, _pos| {
                let _ = ended.emit(DRAG_ENDED_EVENT, ());
            },
            drag::Options { skip_animatation_on_cancel_or_failure: false, mode: drag::DragMode::Copy },
        );
        let _ = tx.send(r.map_err(|e| e.to_string()));
    })
    .map_err(CommandError::internal)?;
    rx.await
        .map_err(CommandError::internal)?
        .map_err(|e| CommandError::internal(format!("Couldn't start the drag: {e}")))?;
    Ok(DragOutResult { started: true, downloading: 0 })
}
