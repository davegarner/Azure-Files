//! Moving file contents, with progress and cancellation. [`plan`] works out
//! what to transfer; [`resume`] uploads and downloads so that an interruption
//! costs little: dropped connections are waited out, and a transfer that
//! stopped can go on later. Here are the simple forms, which start afresh and
//! leave nothing behind when they fail.

pub mod between;
pub mod plan;
mod resume;

pub(crate) use resume::is_partial;
pub use resume::{resume_download, resume_upload, Checkpoint, Progress, ReportFn, ResumePoint};

use std::{
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use futures::TryStreamExt;

use crate::storage::{CancelToken, ProgressFn, Storage, StorageError, TransferError};

/// The first `max` bytes of a file (all of it when shorter), for previews.
pub async fn read_start(s: &dyn Storage, container: &str, name: &str, max: usize) -> Result<Vec<u8>, StorageError> {
    let mut body = s.download_stream(container, name).await?;
    let mut out = Vec::new();
    while out.len() < max {
        let Some(chunk) = body.try_next().await? else { break };
        out.extend_from_slice(&chunk[..chunk.len().min(max - out.len())]);
    }
    Ok(out)
}

/// Download `container/blob_name` to `dest`. Returns bytes.
pub async fn download_blob(
    s: &dyn Storage,
    container: &str,
    blob_name: &str,
    dest: &Path,
    progress: ProgressFn,
    cancel: &CancelToken,
) -> Result<u64, TransferError> {
    download_once(s, container, blob_name, None, dest, progress, cancel).await
}

/// The same for an earlier version of the file (see [`Storage::list_versions`]).
pub async fn download_version(
    s: &dyn Storage,
    container: &str,
    blob_name: &str,
    version: &str,
    dest: &Path,
    progress: ProgressFn,
    cancel: &CancelToken,
) -> Result<u64, TransferError> {
    download_once(s, container, blob_name, Some(version), dest, progress, cancel).await
}

async fn download_once(
    s: &dyn Storage,
    container: &str,
    blob_name: &str,
    version: Option<&str>,
    dest: &Path,
    progress: ProgressFn,
    cancel: &CancelToken,
) -> Result<u64, TransferError> {
    let point = Checkpoint::default();
    let last = AtomicU64::new(0);
    let report: ReportFn = Arc::new(move |p| {
        if let Progress::Done(n) = p {
            progress(n.saturating_sub(last.swap(n, Ordering::Relaxed)));
        }
    });
    let result = resume_download(s, container, blob_name, version, dest, &point, report, cancel).await;
    if result.is_err() {
        point.discard_download(dest).await;
    }
    result
}
