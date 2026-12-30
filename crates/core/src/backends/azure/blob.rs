//! Blob operations through the Azure SDK: delete (respecting the account's
//! soft-delete policy), restore (undelete), permanent delete ("purge"),
//! server-side copy, properties and block upload.
//!
//! Azure facts the delete side is built around (Delete Blob REST docs):
//! - Soft-delete is an account setting; a normal delete is soft when enabled.
//! - `deletetype=permanent` only works on soft-deleted *snapshots or versions*,
//!   and only when the account allows permanent delete. A soft-deleted base
//!   blob cannot be purged before its retention period ends.
//!
//! Upload: files <= `SINGLE_PUT_MAX` go in one request; larger files are read
//! in `BLOCK_SIZE` blocks, staged `PARALLEL_BLOCKS` at a time, then committed.
//! An interrupted upload continues with the blocks Azure doesn't have yet.
//! Memory use is bounded to ~PARALLEL_BLOCKS * BLOCK_SIZE.

use std::{collections::HashSet, path::Path};

use azure_core::{
    error::ErrorKind,
    http::{Method, Request, RequestContent, StatusCode},
};
use azure_storage_blob::models::{
    BlobClientDeleteOptions, BlobClientGetPropertiesResultHeaders, BlobClientStartCopyFromUrlResultHeaders,
    BlockBlobClientCommitBlockListOptions, BlockBlobClientUploadOptions, BlockListType, BlockLookupList, CopyStatus,
    DeleteSnapshotsOptionType,
};
use azure_storage_blob::BlockBlobClient;
use futures::{StreamExt, TryStreamExt};

use super::{client::AccountClient, listing::list_snapshots_and_versions};
use crate::{
    backends::upload::{guess_content_type, parallel, read_block_async},
    storage::{check, unless_cancelled, BlobProperties, CancelToken, DeletePolicy, ProgressFn, PurgeOutcome, SessionSlot, TransferError, UploadSession},
};

pub const BLOCK_SIZE: usize = 8 * 1024 * 1024;
pub const SINGLE_PUT_MAX: u64 = BLOCK_SIZE as u64;
pub const PARALLEL_BLOCKS: usize = 4;

pub async fn delete_policy(client: &AccountClient) -> DeletePolicy {
    let unknown = DeletePolicy {
        known: false,
        soft_delete_enabled: false,
        retention_days: None,
        allow_permanent_delete: false,
        recycle_bin: false,
    };
    let Ok(rsp) = client.service.get_properties(None).await else { return unknown };
    let Ok(props) = rsp.into_model() else { return unknown };
    let p = props.delete_retention_policy.unwrap_or_default();
    let enabled = p.enabled.unwrap_or(false);
    DeletePolicy {
        known: true,
        soft_delete_enabled: enabled,
        retention_days: if enabled { p.days.and_then(|d| u32::try_from(d).ok()) } else { None },
        allow_permanent_delete: enabled && p.allow_permanent_delete.unwrap_or(false),
        recycle_bin: false,
    }
}

/// Delete a blob and its snapshots (soft when the account has soft-delete).
pub async fn delete_blob(client: &AccountClient, container: &str, name: &str) -> azure_core::Result<()> {
    let options = BlobClientDeleteOptions { delete_snapshots: Some(DeleteSnapshotsOptionType::Include), ..Default::default() };
    client.service.blob_container_client(container).blob_client(name).delete(Some(options)).await?;
    Ok(())
}

pub async fn undelete_blob(client: &AccountClient, container: &str, name: &str) -> azure_core::Result<()> {
    client.service.blob_container_client(container).blob_client(name).undelete(None).await?;
    Ok(())
}

/// Permanently delete every soft-deleted snapshot and version of `name`.
pub async fn purge_blob(client: &AccountClient, container: &str, name: &str) -> azure_core::Result<PurgeOutcome> {
    let mut outcome = PurgeOutcome::default();
    for b in list_snapshots_and_versions(client, container, name, "deleted,snapshots,versions").await? {
        if !b.entry.deleted {
            continue;
        }
        let (key, value) = match (&b.snapshot, &b.version_id) {
            (Some(s), _) => ("snapshot", s),
            (None, Some(v)) => ("versionid", v),
            (None, None) => {
                outcome.base_still_soft_deleted = true;
                continue;
            }
        };
        let mut url = client.service.blob_container_client(container).blob_client(name).url().clone();
        url.query_pairs_mut().append_pair(key, value).append_pair("deletetype", "permanent");
        client.send_raw(&mut Request::new(url, Method::Delete), &[202]).await?;
        outcome.purged += 1;
    }
    Ok(outcome)
}

pub async fn blob_exists(client: &AccountClient, container: &str, name: &str) -> azure_core::Result<bool> {
    client.service.blob_container_client(container).blob_client(name).exists().await
}

/// Create (or replace with) a zero-byte blob.
pub async fn put_empty(client: &AccountClient, container: &str, name: &str) -> azure_core::Result<()> {
    let blob = client.service.blob_container_client(container).blob_client(name);
    blob.upload(RequestContent::from(Vec::<u8>::new()), None).await?;
    Ok(())
}

const COPY_POLL: std::time::Duration = std::time::Duration::from_millis(500);
const COPY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Server-side copy between containers of the same account; waits for a
/// pending copy to finish.
pub async fn copy_blob_between(
    client: &AccountClient,
    src_container: &str,
    from: &str,
    dest_container: &str,
    to: &str,
) -> azure_core::Result<()> {
    // The source URL carries the SAS when the account uses SAS auth.
    let source = client.service.blob_container_client(src_container).blob_client(from).url().to_string();
    copy_from(client, source, from, dest_container, to).await
}

/// Copy the blob at `source` (a URL in the same account), known to the user
/// as `from`, and wait for the copy to finish.
pub(super) async fn copy_from(
    client: &AccountClient,
    source: String,
    from: &str,
    dest_container: &str,
    to: &str,
) -> azure_core::Result<()> {
    let dest = client.service.blob_container_client(dest_container).blob_client(to);
    let rsp = dest.start_copy_from_url(source, None).await?;
    let mut status = rsp.copy_status()?;
    let started = std::time::Instant::now();
    while status == Some(CopyStatus::Pending) {
        if started.elapsed() > COPY_TIMEOUT {
            return Err(azure_core::Error::with_message(ErrorKind::Other, format!("copy of {from} timed out")));
        }
        tokio::time::sleep(COPY_POLL).await;
        status = dest.get_properties(None).await?.copy_status()?;
    }
    match status {
        Some(CopyStatus::Success) | None => Ok(()),
        Some(other) => Err(azure_core::Error::with_message(ErrorKind::Other, format!("copy of {from} ended as {other:?}"))),
    }
}

/// Read a blob's system properties and metadata (Get Blob Properties).
pub async fn blob_properties(client: &AccountClient, container: &str, name: &str) -> azure_core::Result<BlobProperties> {
    use base64::{engine::general_purpose::STANDARD as B64, Engine};
    let blob = client.service.blob_container_client(container).blob_client(name);
    let mut url = blob.url().clone();
    url.set_query(None);
    let rsp = blob.get_properties(None).await?;
    let ms = |t: Option<azure_core::time::OffsetDateTime>| t.map(|t| (t.unix_timestamp_nanos() / 1_000_000) as i64);
    Ok(BlobProperties {
        name: name.to_string(),
        url: url.to_string(),
        size: rsp.content_length()?,
        content_type: rsp.content_type()?,
        content_encoding: rsp.content_encoding()?,
        content_language: rsp.content_language()?,
        content_disposition: rsp.content_disposition()?,
        cache_control: rsp.cache_control()?,
        content_md5: rsp.content_md5()?.map(|b| B64.encode(b)),
        etag: rsp.etag()?.map(|e| e.to_string()),
        created_ms: ms(rsp.creation_time()?),
        last_modified_ms: ms(rsp.last_modified()?),
        blob_type: rsp.blob_type()?.map(|t| t.to_string()),
        access_tier: rsp.access_tier()?,
        access_tier_inferred: rsp.access_tier_inferred()?,
        archive_status: rsp.archive_status()?.map(|s| s.to_string()),
        lease_state: rsp.lease_state()?.map(|s| s.to_string()),
        lease_status: rsp.lease_status()?.map(|s| s.to_string()),
        server_encrypted: rsp.is_server_encrypted()?,
        version_id: rsp.version_id()?,
        metadata: rsp.metadata()?.into_iter().collect(),
    })
}

/// Azure container naming rules.
pub fn validate_container_name(name: &str) -> Result<(), String> {
    let ok_len = (3..=63).contains(&name.len());
    let ok_chars = name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    let ok_ends = name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().last().is_some_and(|c| c.is_ascii_alphanumeric());
    if ok_len && ok_chars && ok_ends && !name.contains("--") {
        Ok(())
    } else {
        Err("container names are 3-63 characters: lowercase letters, digits and single hyphens, starting and ending with a letter or digit".into())
    }
}

pub async fn create_container(client: &AccountClient, name: &str) -> azure_core::Result<()> {
    client.service.blob_container_client(name).create(None).await?;
    Ok(())
}

pub async fn delete_container(client: &AccountClient, name: &str) -> azure_core::Result<()> {
    client.service.blob_container_client(name).delete(None).await?;
    Ok(())
}

/// Azure allows at most this many blocks in a blob.
const MAX_BLOCKS: usize = 50_000;

/// Block ids of one upload. They start with a random tag, so an upload never
/// takes another's blocks for its own. All ids in a blob must have the same
/// length: 12, as in earlier versions of the app, whose blocks may linger.
fn block_id(tag: &str, index: usize) -> Vec<u8> {
    format!("{tag}{index:05}").into_bytes()
}

fn new_tag() -> String {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).expect("OS random number generator unavailable");
    format!("{:08x}", u32::from_le_bytes(b))[1..].to_string()
}

/// Which blocks of the upload `tag` Azure already has. Committed ones count
/// too: the answer to an earlier commit may have been lost.
async fn blocks_present(client: &BlockBlobClient, tag: &str, len_of: impl Fn(usize) -> u64) -> Result<HashSet<usize>, TransferError> {
    let list = match client.get_block_list(BlockListType::All, None).await {
        Ok(rsp) => rsp.into_model()?,
        Err(e) if e.http_status() == Some(StatusCode::NotFound) => return Ok(HashSet::new()),
        Err(e) => return Err(e.into()),
    };
    let blocks = list.uncommitted_blocks.into_iter().chain(list.committed_blocks).flatten();
    Ok(blocks
        .filter_map(|b| {
            let index = std::str::from_utf8(&b.name?).ok()?.strip_prefix(tag)?.parse::<usize>().ok()?;
            (index < MAX_BLOCKS && b.size? == len_of(index) as i64).then_some(index)
        })
        .collect())
}

/// Upload a local file to `container/blob_name` (overwrites), continuing the
/// upload in `session` if there is one. Returns the file's size.
pub async fn upload(
    client: &AccountClient,
    container: &str,
    blob_name: &str,
    path: &Path,
    session: &SessionSlot,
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
        unless_cancelled(cancel, async { block_client.upload(RequestContent::from(data), Some(options)).await }).await?;
        progress(size);
        return Ok(size);
    }

    let blocks = size.div_ceil(BLOCK_SIZE as u64) as usize;
    let len_of = |i: usize| size.saturating_sub(i as u64 * BLOCK_SIZE as u64).min(BLOCK_SIZE as u64);
    let (tag, present) = match session.get() {
        Some(s) => {
            let present = blocks_present(&block_client, &s.id, len_of).await?;
            (s.id, present)
        }
        None => {
            let tag = new_tag();
            session.set(Some(UploadSession { id: tag.clone(), secret: false }));
            (tag, HashSet::new())
        }
    };
    if !present.is_empty() {
        progress(present.iter().map(|&i| len_of(i)).sum());
    }

    let stage = |i: usize| {
        let (block_client, tag) = (&block_client, &tag);
        let progress = progress.clone();
        let path = path.to_path_buf();
        async move {
            check(cancel)?;
            let len = len_of(i);
            let data = read_block_async(path, i as u64 * BLOCK_SIZE as u64, len as usize).await?;
            check(cancel)?;
            unless_cancelled(cancel, async { block_client.stage_block(&block_id(tag, i), len, RequestContent::from(data), None).await }).await?;
            progress(len);
            Ok::<_, TransferError>(())
        }
    };
    let missing = (0..blocks).filter(|i| !present.contains(i));
    futures::stream::iter(missing).map(stage).buffer_unordered(parallel(PARALLEL_BLOCKS)).try_collect::<Vec<()>>().await?;

    check(cancel)?;
    let ids = (0..blocks).map(|i| block_id(&tag, i)).collect();
    let list = BlockLookupList { committed: None, latest: Some(ids), uncommitted: None };
    let options = BlockBlobClientCommitBlockListOptions { blob_content_type: Some(content_type), ..Default::default() };
    block_client.commit_block_list(list.try_into()?, Some(options)).await?;
    Ok(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_ids_fixed_width() {
        let tag = new_tag();
        assert_eq!((block_id(&tag, 0).len(), block_id(&tag, MAX_BLOCKS - 1).len()), (12, 12));
        assert_ne!(block_id(&tag, 1), block_id(&tag, 2));
    }

    #[test]
    fn container_names() {
        for ok in ["abc", "my-container-1", "a1b"] {
            assert!(validate_container_name(ok).is_ok(), "{ok}");
        }
        for bad in ["ab", "Abc", "-abc", "abc-", "a--b", "a_b", &"a".repeat(64)] {
            assert!(validate_container_name(bad).is_err(), "{bad}");
        }
    }
}
