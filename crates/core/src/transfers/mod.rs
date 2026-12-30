//! Moving file contents, with progress and cancellation. [`plan`] works out
//! what to transfer; uploads are sent by each backend its own way
//! ([`Storage::upload_file`]); downloads are written here, to `<dest>.part`,
//! renamed over `<dest>` only on success.

pub mod between;
pub mod plan;

use std::{
    future::Future,
    path::{Path, PathBuf},
};

use futures::TryStreamExt;
use tokio::io::AsyncWriteExt;

use crate::storage::{check, ByteStream, CancelToken, ProgressFn, Storage, StorageError, TransferError};

fn part_path(dest: &Path) -> PathBuf {
    let mut p = dest.as_os_str().to_owned();
    p.push(".part");
    PathBuf::from(p)
}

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

/// Download `container/blob_name` to `dest` via `<dest>.part`. Returns bytes.
pub async fn download_blob(
    s: &dyn Storage,
    container: &str,
    blob_name: &str,
    dest: &Path,
    progress: ProgressFn,
    cancel: &CancelToken,
) -> Result<u64, TransferError> {
    save(s.download_stream(container, blob_name), dest, progress, cancel).await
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
    save(s.download_version(container, blob_name, version), dest, progress, cancel).await
}

async fn save(
    content: impl Future<Output = Result<ByteStream, StorageError>>,
    dest: &Path,
    progress: ProgressFn,
    cancel: &CancelToken,
) -> Result<u64, TransferError> {
    check(cancel)?;
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(TransferError::io(dir))?;
    }
    let part = part_path(dest);
    let result = async {
        let mut body = content.await?;
        let mut file = tokio::fs::File::create(&part).await.map_err(TransferError::io(&part))?;
        let mut total = 0u64;
        while let Some(chunk) = body.try_next().await? {
            check(cancel)?;
            file.write_all(&chunk).await.map_err(TransferError::io(&part))?;
            total += chunk.len() as u64;
            progress(chunk.len() as u64);
        }
        file.flush().await.map_err(TransferError::io(&part))?;
        file.sync_all().await.map_err(TransferError::io(&part))?;
        drop(file);
        tokio::fs::rename(&part, dest).await.map_err(TransferError::io(dest))?;
        Ok(total)
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&part).await; // never leave partial files behind
    }
    result
}
