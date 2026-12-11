//! Uploads and downloads with streaming progress and cancellation.
//!
//! - Upload: files <= `SINGLE_PUT_MAX` in one request; larger files are read
//!   in `BLOCK_SIZE` blocks, staged `PARALLEL_BLOCKS` at a time, then
//!   committed. Memory use is bounded to ~PARALLEL_BLOCKS * BLOCK_SIZE.
//! - Download: the SDK's partitioned download is consumed as a stream and
//!   written to `<dest>.part`, renamed over `<dest>` only on success.
//! - Local paths built from blob names are sanitised so a blob called
//!   `../../x` can never escape the chosen download folder.

use std::{
    io::{Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use azure_core::http::RequestContent;
use azure_storage_blob::models::{BlockBlobClientCommitBlockListOptions, BlockBlobClientUploadOptions, BlockLookupList};
use futures::{StreamExt, TryStreamExt};
use tokio::io::AsyncWriteExt;

use crate::{client::AccountClient, listing::BlobEntry};

pub const BLOCK_SIZE: usize = 8 * 1024 * 1024;
pub const SINGLE_PUT_MAX: u64 = BLOCK_SIZE as u64;
pub const PARALLEL_BLOCKS: usize = 4;

/// Called with the number of bytes just transferred (a delta).
pub type ProgressFn = Arc<dyn Fn(u64) + Send + Sync>;

#[derive(Clone, Default, Debug)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error("cancelled")]
    Cancelled,
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{0}")]
    Storage(#[from] azure_core::Error),
    #[error("unsafe blob name for a local path: {0}")]
    UnsafeName(String),
}

impl TransferError {
    fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Self + '_ {
        move |source| TransferError::Io { path: path.to_path_buf(), source }
    }

    /// Storage auth failure (expired Entra session etc.).
    pub fn is_auth(&self) -> bool {
        matches!(self, TransferError::Storage(e) if *e.kind() == azure_core::error::ErrorKind::Credential)
    }
}

fn check(cancel: &CancelToken) -> Result<(), TransferError> {
    if cancel.is_cancelled() { Err(TransferError::Cancelled) } else { Ok(()) }
}

/// Content type from file extension; Azure's default otherwise.
pub fn guess_content_type(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "txt" | "log" | "md" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" => "text/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// Fixed-width block id: all ids in a blob must have equal length.
pub fn block_id(index: usize) -> Vec<u8> {
    format!("blk-{index:08}").into_bytes()
}

fn read_block(path: &Path, offset: u64, len: usize) -> Result<Vec<u8>, TransferError> {
    let mut f = std::fs::File::open(path).map_err(TransferError::io(path))?;
    f.seek(SeekFrom::Start(offset)).map_err(TransferError::io(path))?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).map_err(TransferError::io(path))?;
    Ok(buf)
}

async fn read_block_async(path: PathBuf, offset: u64, len: usize) -> Result<Vec<u8>, TransferError> {
    tokio::task::spawn_blocking(move || read_block(&path, offset, len))
        .await
        .map_err(|e| TransferError::Io { path: PathBuf::new(), source: std::io::Error::other(e) })?
}

/// Upload a local file to `container/blob_name` (overwrites). Returns bytes sent.
pub async fn upload_file(
    client: &AccountClient,
    container: &str,
    blob_name: &str,
    path: &Path,
    progress: ProgressFn,
    cancel: &CancelToken,
) -> Result<u64, TransferError> {
    check(cancel)?;
    let size = tokio::fs::metadata(path).await.map_err(TransferError::io(path))?.len();
    let content_type = guess_content_type(path).to_string();
    let block_client = client.service.blob_container_client(container).blob_client(blob_name).block_blob_client();

    if size <= SINGLE_PUT_MAX {
        let data = read_block_async(path.to_path_buf(), 0, size as usize).await?;
        check(cancel)?;
        let options = BlockBlobClientUploadOptions { blob_content_type: Some(content_type), ..Default::default() };
        block_client.upload(RequestContent::from(data), Some(options)).await?;
        progress(size);
        return Ok(size);
    }

    let blocks = size.div_ceil(BLOCK_SIZE as u64) as usize;
    let stage = |i: usize| {
        let block_client = &block_client;
        let progress = progress.clone();
        let path = path.to_path_buf();
        async move {
            check(cancel)?;
            let offset = i as u64 * BLOCK_SIZE as u64;
            let len = (size - offset).min(BLOCK_SIZE as u64) as usize;
            let data = read_block_async(path, offset, len).await?;
            check(cancel)?;
            block_client.stage_block(&block_id(i), len as u64, RequestContent::from(data), None).await?;
            progress(len as u64);
            Ok::<_, TransferError>(())
        }
    };
    futures::stream::iter(0..blocks).map(stage).buffer_unordered(PARALLEL_BLOCKS).try_collect::<Vec<()>>().await?;

    check(cancel)?;
    let list = BlockLookupList { committed: None, latest: Some((0..blocks).map(block_id).collect()), uncommitted: None };
    let options = BlockBlobClientCommitBlockListOptions { blob_content_type: Some(content_type), ..Default::default() };
    block_client.commit_block_list(list.try_into()?, Some(options)).await?;
    Ok(size)
}

fn part_path(dest: &Path) -> PathBuf {
    let mut p = dest.as_os_str().to_owned();
    p.push(".part");
    PathBuf::from(p)
}

/// Download `container/blob_name` to `dest` via `<dest>.part`. Returns bytes.
pub async fn download_blob(
    client: &AccountClient,
    container: &str,
    blob_name: &str,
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
        let blob = client.service.blob_container_client(container).blob_client(blob_name);
        let mut body = blob.download(None).await?.body;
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

pub async fn blob_exists(client: &AccountClient, container: &str, blob_name: &str) -> Result<bool, TransferError> {
    Ok(client.service.blob_container_client(container).blob_client(blob_name).exists().await?)
}

/// Every blob under `prefix` (recursive, flat), for folder downloads.
pub async fn list_all_under(client: &AccountClient, container: &str, prefix: &str) -> Result<Vec<BlobEntry>, TransferError> {
    let options = azure_storage_blob::models::BlobContainerClientListBlobsOptions {
        prefix: (!prefix.is_empty()).then(|| prefix.to_string()),
        ..Default::default()
    };
    let mut pager = client.service.blob_container_client(container).list_blobs(Some(options))?;
    let mut out = Vec::new();
    while let Some(b) = pager.try_next().await? {
        let Some(name) = b.name else { continue };
        let props = b.properties;
        out.push(BlobEntry {
            name,
            size: props.as_ref().and_then(|p| p.content_length).unwrap_or(0),
            last_modified_ms: None,
            content_type: props.and_then(|p| p.content_type),
            access_tier: None,
            deleted: false,
            remaining_retention_days: None,
        });
    }
    Ok(out)
}

/// A local file to upload and the blob name it maps to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadItem {
    pub local_path: PathBuf,
    pub blob_name: String,
    pub size: u64,
}

/// Expand files and folders (recursively) into upload items under `prefix`.
/// A folder `C:\x\Photos` uploads as `<prefix>Photos/...`.
pub fn expand_uploads(paths: &[PathBuf], prefix: &str) -> Result<Vec<UploadItem>, TransferError> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<UploadItem>, prefix: &str) -> Result<(), TransferError> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(TransferError::io(dir))?
            .collect::<Result<_, _>>()
            .map_err(TransferError::io(dir))?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let ft = e.file_type().map_err(TransferError::io(&p))?;
            if ft.is_symlink() {
                continue; // avoid cycles and surprising uploads
            } else if ft.is_dir() {
                walk(&p, &format!("{rel}{name}/"), out, prefix)?;
            } else {
                let size = e.metadata().map_err(TransferError::io(&p))?.len();
                out.push(UploadItem { local_path: p, blob_name: format!("{prefix}{rel}{name}"), size });
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    for p in paths {
        let meta = std::fs::symlink_metadata(p).map_err(TransferError::io(p))?;
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if meta.is_dir() {
            walk(p, &format!("{name}/"), &mut out, prefix)?;
        } else if meta.is_file() {
            out.push(UploadItem { local_path: p.clone(), blob_name: format!("{prefix}{name}"), size: meta.len() });
        }
    }
    Ok(out)
}

/// Map a blob name to a path inside `dest_dir`, dropping `strip_prefix`.
/// Rejects names that would escape `dest_dir`; replaces characters invalid
/// on Windows.
pub fn local_path_for(dest_dir: &Path, blob_name: &str, strip_prefix: &str) -> Result<PathBuf, TransferError> {
    let rel = blob_name.strip_prefix(strip_prefix).unwrap_or(blob_name);
    let mut out = dest_dir.to_path_buf();
    let mut any = false;
    for seg in rel.split('/').filter(|s| !s.is_empty()) {
        let cleaned: String = seg
            .chars()
            .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c })
            .collect();
        let mut cleaned = cleaned.trim_end_matches([' ', '.']).to_string();
        if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
            return Err(TransferError::UnsafeName(blob_name.to_string()));
        }
        // Windows device names (CON, NUL, COM1.txt, ...) would open a device.
        let stem = cleaned.split('.').next().unwrap_or("").to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.len() == 4
                && stem.as_bytes()[3].is_ascii_digit()
                && stem.as_bytes()[3] != b'0');
        if reserved {
            cleaned.insert(0, '_');
        }
        // Must be a single normal component.
        let mut comps = Path::new(&cleaned).components();
        if !matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None)) {
            return Err(TransferError::UnsafeName(blob_name.to_string()));
        }
        out.push(cleaned);
        any = true;
    }
    if !any {
        return Err(TransferError::UnsafeName(blob_name.to_string()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_ids_fixed_width() {
        assert_eq!(block_id(0).len(), block_id(99_999).len());
        assert_ne!(block_id(1), block_id(2));
    }

    #[test]
    fn content_types() {
        assert_eq!(guess_content_type(Path::new("a/B.JPG")), "image/jpeg");
        assert_eq!(guess_content_type(Path::new("noext")), "application/octet-stream");
    }

    #[test]
    fn local_paths_are_confined() {
        let d = Path::new("dl");
        assert_eq!(local_path_for(d, "photos/2024/a.jpg", "photos/").unwrap(), d.join("2024").join("a.jpg"));
        assert_eq!(local_path_for(d, "a.jpg", "").unwrap(), d.join("a.jpg"));
        assert_eq!(local_path_for(d, "x/what?.txt", "").unwrap(), d.join("x").join("what_.txt"));
        assert_eq!(local_path_for(d, "a//b", "").unwrap(), d.join("a").join("b"));
        // ':' is replaced, so a drive-like name is just a file name.
        assert_eq!(local_path_for(d, "C:", "").unwrap(), d.join("C_"));
        // Windows device names are prefixed.
        assert_eq!(local_path_for(d, "x/CON", "").unwrap(), d.join("x").join("_CON"));
        assert_eq!(local_path_for(d, "com1.txt", "").unwrap(), d.join("_com1.txt"));
        assert_eq!(local_path_for(d, "COM10.txt", "").unwrap(), d.join("COM10.txt"));
        assert_eq!(local_path_for(d, "console.log", "").unwrap(), d.join("console.log"));
        for bad in ["../evil", "a/../../evil", "./x/..", "", "/", "..", "a/..."] {
            assert!(local_path_for(d, bad, "").is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn expand_uploads_walks_folders() {
        let root = std::env::temp_dir().join(format!("abc-expand-{}", crate::accounts::new_account_id()));
        std::fs::create_dir_all(root.join("Photos/2024")).unwrap();
        std::fs::write(root.join("Photos/a.txt"), b"aa").unwrap();
        std::fs::write(root.join("Photos/2024/b.txt"), b"bbb").unwrap();
        std::fs::write(root.join("single.txt"), b"s").unwrap();

        let items = expand_uploads(&[root.join("Photos"), root.join("single.txt")], "docs/").unwrap();
        let names: Vec<_> = items.iter().map(|i| (i.blob_name.as_str(), i.size)).collect();
        assert_eq!(names, vec![("docs/Photos/2024/b.txt", 3), ("docs/Photos/a.txt", 2), ("docs/single.txt", 1)]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cancel_token() {
        let t = CancelToken::new();
        let t2 = t.clone();
        assert!(!t.is_cancelled());
        t2.cancel();
        assert!(matches!(check(&t), Err(TransferError::Cancelled)));
    }
}
