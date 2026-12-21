//! Blob management: delete (respecting the account's soft-delete policy),
//! restore (undelete) and permanent delete ("purge").
//!
//! Azure facts this module is built around (Delete Blob REST docs):
//! - Soft-delete is an account setting; a normal delete is soft when enabled.
//! - `deletetype=permanent` only works on soft-deleted *snapshots or versions*,
//!   and only when the account allows permanent delete. A soft-deleted base
//!   blob cannot be purged before its retention period ends.

use std::future::Future;

use azure_core::{
    error::ErrorKind,
    http::{Method, Request, RequestContent},
};
use azure_storage_blob::models::{
    BlobClientDeleteOptions, BlobClientGetPropertiesResultHeaders, BlobClientStartCopyFromUrlResultHeaders, CopyStatus,
    DeleteSnapshotsOptionType,
};
use futures::StreamExt;
use serde::Serialize;

use crate::{
    client::AccountClient,
    dfs,
    listing::{list_flat, list_snapshots_and_versions},
};

/// Concurrent requests for bulk operations.
pub const BULK_PARALLEL: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletePolicy {
    /// False when the policy could not be read (e.g. an Entra user without
    /// permission to read service properties); other fields are then unset.
    pub known: bool,
    pub soft_delete_enabled: bool,
    pub retention_days: Option<u32>,
    pub allow_permanent_delete: bool,
}

pub async fn delete_policy(client: &AccountClient) -> DeletePolicy {
    let unknown = DeletePolicy { known: false, soft_delete_enabled: false, retention_days: None, allow_permanent_delete: false };
    let Ok(rsp) = client.service.get_properties(None).await else { return unknown };
    let Ok(props) = rsp.into_model() else { return unknown };
    let p = props.delete_retention_policy.unwrap_or_default();
    let enabled = p.enabled.unwrap_or(false);
    DeletePolicy {
        known: true,
        soft_delete_enabled: enabled,
        retention_days: if enabled { p.days.and_then(|d| u32::try_from(d).ok()) } else { None },
        allow_permanent_delete: enabled && p.allow_permanent_delete.unwrap_or(false),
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

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurgeOutcome {
    /// Soft-deleted snapshots/versions permanently removed.
    pub purged: u32,
    /// The base blob is soft-deleted and Azure cannot purge it early.
    pub base_still_soft_deleted: bool,
}

/// Permanently delete every soft-deleted snapshot and version of `name`.
pub async fn purge_blob(client: &AccountClient, container: &str, name: &str) -> azure_core::Result<PurgeOutcome> {
    let mut outcome = PurgeOutcome::default();
    for b in list_snapshots_and_versions(client, container, name).await? {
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

/// Blob names targeted by an action: `blobs` plus everything under each
/// folder prefix. `deleted` selects soft-deleted (true) or live (false) blobs.
pub async fn expand_targets(
    client: &AccountClient,
    container: &str,
    blobs: &[String],
    folders: &[String],
    deleted: bool,
) -> azure_core::Result<Vec<String>> {
    let mut names: Vec<String> = blobs.to_vec();
    for f in folders {
        let entries = list_flat(client, container, f, deleted).await?;
        // Live HNS directory entries are folders, not blobs to act on. A
        // *deleted* directory entry is kept: undeleting it restores its tree.
        names.extend(
            entries
                .into_iter()
                .filter(|e| e.deleted == deleted && (deleted || !e.is_directory))
                .map(|e| e.name),
        );
    }
    names.sort();
    names.dedup();
    Ok(names)
}

/// Delete selected blobs and folders. Hierarchical namespace: each folder is
/// one recursive directory delete (soft-deleted as a unit when soft delete is
/// on). Flat namespace: every blob under each folder is deleted.
pub async fn delete_selection(
    client: &AccountClient,
    container: &str,
    blobs: &[String],
    folders: &[String],
) -> azure_core::Result<BulkResult> {
    if !client.is_hns(container).await? {
        let names = expand_targets(client, container, blobs, folders, false).await?;
        return Ok(bulk(client, container, names, BulkAction::Delete).await);
    }
    let mut out = bulk(client, container, blobs.to_vec(), BulkAction::Delete).await;
    let dirs = run_each(folders.to_vec(), |f| async move {
        let r = dfs::delete_path(client, container, &f, true).await;
        (f, r)
    })
    .await;
    out.merge(dirs);
    Ok(out)
}

/// Result of a bulk action.
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkResult {
    pub succeeded: u32,
    pub failed: Vec<BulkFailure>,
    /// Purge only: snapshots/versions removed.
    pub purged: u32,
    /// Purge only: base blobs Azure would not purge before retention ends.
    pub not_purgeable: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BulkFailure {
    pub name: String,
    pub error: String,
    /// Credential failure (sign-in required).
    #[serde(skip)]
    pub auth: bool,
}

impl BulkFailure {
    fn new(name: String, error: String, e: &azure_core::Error) -> Self {
        Self { name, error, auth: is_auth_error(e) }
    }

    fn from_error(name: String, e: &azure_core::Error) -> Self {
        Self::new(name, e.to_string(), e)
    }
}

impl BulkResult {
    /// Count one item's outcome.
    fn record(&mut self, name: String, r: azure_core::Result<()>) {
        match r {
            Ok(()) => self.succeeded += 1,
            Err(e) => self.failed.push(BulkFailure::from_error(name, &e)),
        }
    }

    /// Every item failed with the same error (e.g. the account couldn't be checked).
    fn all_failed(names: impl IntoIterator<Item = String>, e: &azure_core::Error) -> Self {
        let mut out = Self { failed: names.into_iter().map(|n| BulkFailure::from_error(n, e)).collect(), ..Self::default() };
        out.sort_failures();
        out
    }

    /// Add another result's successes and failures (failures stay sorted by name).
    fn merge(&mut self, other: BulkResult) {
        self.succeeded += other.succeeded;
        self.failed.extend(other.failed);
        self.sort_failures();
    }

    fn sort_failures(&mut self) {
        self.failed.sort_by(|a, b| a.name.cmp(&b.name));
    }
}

/// Credential failures mean "sign in again" rather than "this item failed".
fn is_auth_error(e: &azure_core::Error) -> bool {
    *e.kind() == ErrorKind::Credential
}

/// Run `op` on every item, `BULK_PARALLEL` at a time, never stopping early;
/// each call returns the item's name and outcome. Failures are sorted by name.
async fn run_each<T, F, Fut>(items: Vec<T>, op: F) -> BulkResult
where
    F: FnMut(T) -> Fut,
    Fut: Future<Output = (String, azure_core::Result<()>)>,
{
    let results: Vec<(String, azure_core::Result<()>)> =
        futures::stream::iter(items).map(op).buffer_unordered(BULK_PARALLEL).collect().await;
    let mut out = BulkResult::default();
    for (name, r) in results {
        out.record(name, r);
    }
    out.sort_failures();
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulkAction {
    Delete,
    Restore,
    Purge,
}

/// Run `action` on every name, `BULK_PARALLEL` at a time; never stops early.
pub async fn bulk(client: &AccountClient, container: &str, names: Vec<String>, action: BulkAction) -> BulkResult {
    let results: Vec<(String, azure_core::Result<Option<PurgeOutcome>>)> = futures::stream::iter(names)
        .map(|name| async move {
            let r = match action {
                BulkAction::Delete => delete_blob(client, container, &name).await.map(|_| None),
                BulkAction::Restore => undelete_blob(client, container, &name).await.map(|_| None),
                BulkAction::Purge => purge_blob(client, container, &name).await.map(Some),
            };
            (name, r)
        })
        .buffer_unordered(BULK_PARALLEL)
        .collect()
        .await;

    let mut out = BulkResult::default();
    for (name, r) in results {
        match r {
            Ok(Some(p)) => {
                out.succeeded += 1;
                out.purged += p.purged;
                if p.base_still_soft_deleted {
                    out.not_purgeable.push(name);
                }
            }
            Ok(None) => out.succeeded += 1,
            Err(e) => out.failed.push(BulkFailure::from_error(name, &e)),
        }
    }
    out.not_purgeable.sort();
    out.sort_failures();
    out
}

// ---------- rename / copy ----------

const COPY_POLL: std::time::Duration = std::time::Duration::from_millis(500);
const COPY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Server-side copy within one container; waits for a pending copy to finish.
pub async fn copy_blob(client: &AccountClient, container: &str, from: &str, to: &str) -> azure_core::Result<()> {
    copy_blob_between(client, container, from, container, to).await
}

/// Server-side copy between containers of the same account.
pub async fn copy_blob_between(
    client: &AccountClient,
    src_container: &str,
    from: &str,
    dest_container: &str,
    to: &str,
) -> azure_core::Result<()> {
    // The source URL carries the SAS when the account uses SAS auth.
    let source = client.service.blob_container_client(src_container).blob_client(from).url().to_string();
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

/// Copy `from` to `to`, then delete `from`. If the delete fails after a good
/// copy, the error says so: the data then exists under both names.
async fn move_blob(
    client: &AccountClient,
    src_container: &str,
    from: &str,
    dest_container: &str,
    to: &str,
) -> azure_core::Result<()> {
    copy_blob_between(client, src_container, from, dest_container, to).await?;
    delete_blob(client, src_container, from).await.map_err(|e| {
        azure_core::Error::with_message(ErrorKind::Other, format!("copied to {to} but could not delete the original: {e}"))
    })
}

/// What the Properties dialog shows for one blob (Get Blob Properties).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobProperties {
    pub name: String,
    /// Blob URL without any query string (never exposes a SAS token).
    pub url: String,
    pub size: Option<u64>,
    pub content_type: Option<String>,
    pub content_encoding: Option<String>,
    pub content_language: Option<String>,
    pub content_disposition: Option<String>,
    pub cache_control: Option<String>,
    /// Base64, as Azure Storage Explorer and the portal show it.
    pub content_md5: Option<String>,
    pub etag: Option<String>,
    pub created_ms: Option<i64>,
    pub last_modified_ms: Option<i64>,
    pub blob_type: Option<String>,
    pub access_tier: Option<String>,
    pub access_tier_inferred: Option<bool>,
    pub lease_state: Option<String>,
    pub lease_status: Option<String>,
    pub server_encrypted: Option<bool>,
    pub version_id: Option<String>,
    pub metadata: std::collections::BTreeMap<String, String>,
}

/// Read a blob's system properties and metadata.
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
        lease_state: rsp.lease_state()?.map(|s| s.to_string()),
        lease_status: rsp.lease_status()?.map(|s| s.to_string()),
        server_encrypted: rsp.is_server_encrypted()?,
        version_id: rsp.version_id()?,
        metadata: rsp.metadata()?.into_iter().collect(),
    })
}

/// One blob to move, and whether the destination already exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameItem {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub exists: bool,
}

/// Why planning or a single operation failed. Display gives the same text
/// as before this type existed, so messages to the user don't change.
#[derive(Debug)]
pub enum OpError {
    /// The request can't be done as asked (bad name, folder into itself…).
    Invalid(String),
    /// Azure failed; kept whole so callers can tell an expired sign-in apart.
    Storage(azure_core::Error),
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m) => f.write_str(m),
            Self::Storage(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for OpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Invalid(_) => None,
            Self::Storage(e) => Some(e),
        }
    }
}

impl From<azure_core::Error> for OpError {
    fn from(e: azure_core::Error) -> Self {
        Self::Storage(e)
    }
}

impl From<String> for OpError {
    fn from(m: String) -> Self {
        Self::Invalid(m)
    }
}

impl From<&str> for OpError {
    fn from(m: &str) -> Self {
        Self::Invalid(m.to_string())
    }
}

/// Validate a single path segment typed by the user (file or folder name).
pub fn validate_segment(name: &str) -> Result<(), String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("name is required".into());
    }
    if n.contains('/') || n.contains('\\') {
        return Err("name cannot contain / or \\".into());
    }
    if n == "." || n == ".." {
        return Err("name cannot be . or ..".into());
    }
    if n.len() > 1024 {
        return Err("name is too long".into());
    }
    Ok(())
}

/// Plan renaming a blob or a folder (prefix ending in "/") to `new_name`
/// within the same parent folder.
pub async fn plan_rename(
    client: &AccountClient,
    container: &str,
    from: &str,
    new_name: &str,
) -> Result<Vec<RenameItem>, OpError> {
    validate_segment(new_name)?;
    let new_name = new_name.trim();
    let is_folder = from.ends_with('/');
    let trimmed = from.trim_end_matches('/');
    let parent = trimmed.rfind('/').map(|i| &trimmed[..=i]).unwrap_or("");
    let target = if is_folder { format!("{parent}{new_name}/") } else { format!("{parent}{new_name}") };
    if target == from {
        return Err("the new name is the same as the old one".into());
    }
    if is_folder && target.starts_with(from) {
        return Err("a folder cannot be moved inside itself".into());
    }

    // Hierarchical namespace: one atomic rename of the file or directory.
    if client.is_hns(container).await? {
        let dest = target.trim_end_matches('/');
        let exists = client
            .service
            .blob_container_client(container)
            .blob_client(dest)
            .exists()
            .await
            ?;
        if exists && is_folder {
            return Err(OpError::Invalid(format!("a file or folder named {new_name} already exists here")));
        }
        return Ok(vec![RenameItem { from: from.to_string(), to: target, exists }]);
    }

    let pairs: Vec<(String, String)> = if is_folder {
        list_flat(client, container, from, false)
            .await
            ?
            .into_iter()
            .map(|e| {
                let to = format!("{target}{}", &e.name[from.len()..]);
                (e.name, to)
            })
            .collect()
    } else {
        vec![(from.to_string(), target)]
    };
    if pairs.is_empty() {
        return Err("nothing to rename (the folder is empty)".into());
    }

    let results: Vec<azure_core::Result<RenameItem>> = futures::stream::iter(pairs)
        .map(|(from, to)| async move {
            let exists = client.service.blob_container_client(container).blob_client(&to).exists().await?;
            Ok(RenameItem { from, to, exists })
        })
        .buffered(BULK_PARALLEL)
        .collect()
        .await;
    Ok(results.into_iter().collect::<azure_core::Result<Vec<_>>>()?)
}

/// Flat namespace: copy each item then delete its source (a failed delete
/// after a good copy is reported; the data then exists under both names).
/// Hierarchical namespace: atomic DFS rename (overwrites only items the user
/// confirmed, i.e. `exists == true`).
pub async fn run_renames(client: &AccountClient, container: &str, items: Vec<RenameItem>) -> BulkResult {
    let hns = match client.is_hns(container).await {
        Ok(h) => h,
        Err(e) => return BulkResult::all_failed(items.into_iter().map(|it| it.from), &e),
    };
    run_each(items, |it| async move {
        let r = if hns {
            dfs::rename(client, container, &it.from, &it.to, it.exists).await
        } else {
            move_blob(client, container, &it.from, container, &it.to).await
        };
        (it.from, r)
    })
    .await
}

// ---------- paste (copy / move) and duplicate ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasteMode {
    Copy,
    Move,
}

/// Last path segment: "a/b/c.txt" -> "c.txt", "a/b/" -> "b".
fn leaf(key: &str) -> &str {
    let t = key.trim_end_matches('/');
    t.rsplit('/').next().unwrap_or(t)
}

/// Folder containing `key`: "a/b/c.txt" -> "a/b/", "a/b/" -> "a/", "c" -> "".
fn parent(key: &str) -> &str {
    let t = key.trim_end_matches('/');
    t.rfind('/').map(|i| &t[..=i]).unwrap_or("")
}

/// Finder-style duplicate name for a leaf: n=1 "report copy.pdf", n=2
/// "report copy 2.pdf"; folders (trailing "/") get the suffix on the name.
pub fn copy_name(name: &str, n: u32) -> String {
    let suffix = if n <= 1 { " copy".to_string() } else { format!(" copy {n}") };
    if let Some(base) = name.strip_suffix('/') {
        return format!("{base}{suffix}/");
    }
    match name.rfind('.') {
        // A leading dot (".env") is a hidden file, not an extension.
        Some(i) if i > 0 => format!("{}{suffix}{}", &name[..i], &name[i..]),
        _ => format!("{name}{suffix}"),
    }
}

/// True if a blob named `key` exists, or (for "x/") anything under it does.
async fn name_taken(client: &AccountClient, container: &str, key: &str) -> azure_core::Result<bool> {
    let containers = client.service.blob_container_client(container);
    if containers.blob_client(key.trim_end_matches('/')).exists().await? {
        return Ok(true);
    }
    if key.ends_with('/') {
        let page = crate::listing::list_folder(client, container, key, None, 1, false).await?;
        return Ok(!page.folders.is_empty() || !page.blobs.is_empty());
    }
    Ok(false)
}

const MAX_COPY_NAMES: u32 = 1000;

/// Plan pasting `blobs` and `folders` (full keys in `src_container`) into
/// `dest_prefix` of `dest_container`. Items keep their names; copying into
/// the folder they came from makes "name copy" duplicates instead. Moving
/// within one hierarchical-namespace container plans one atomic rename per
/// selected item; everything else is planned blob by blob.
#[allow(clippy::too_many_arguments)]
pub async fn plan_paste(
    client: &AccountClient,
    src_container: &str,
    blobs: &[String],
    folders: &[String],
    dest_container: &str,
    dest_prefix: &str,
    mode: PasteMode,
) -> Result<Vec<RenameItem>, OpError> {
    let same_container = src_container == dest_container;
    let atomic_move = mode == PasteMode::Move
        && same_container
        && client.is_hns(src_container).await?;
    let tops = blobs.iter().map(|b| (b.as_str(), false)).chain(folders.iter().map(|f| (f.as_str(), true)));

    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut skipped_same_place = 0;
    for (key, is_folder) in tops {
        if is_folder && same_container && dest_prefix.starts_with(key) {
            return Err(OpError::Invalid(format!("can't paste the folder {} into itself", leaf(key))));
        }
        let slash = if is_folder { "/" } else { "" };
        let same_place = same_container && parent(key) == dest_prefix;
        let target = if !same_place {
            format!("{dest_prefix}{}{slash}", leaf(key))
        } else if mode == PasteMode::Move {
            skipped_same_place += 1;
            continue;
        } else {
            let mut found = None;
            for n in 1..=MAX_COPY_NAMES {
                let candidate = format!("{dest_prefix}{}", copy_name(&format!("{}{slash}", leaf(key)), n));
                if !name_taken(client, dest_container, &candidate).await? {
                    found = Some(candidate);
                    break;
                }
            }
            found.ok_or_else(|| format!("too many copies of {} already exist", leaf(key)))?
        };

        if atomic_move || !is_folder {
            pairs.push((key.to_string(), target));
        } else {
            // HNS directory entries are folders; files inside recreate them.
            for e in list_flat(client, src_container, key, false).await? {
                if !e.is_directory {
                    let to = format!("{target}{}", &e.name[key.len()..]);
                    pairs.push((e.name, to));
                }
            }
        }
    }
    if pairs.is_empty() {
        return Err(if skipped_same_place > 0 {
            "the items are already in this folder".into()
        } else {
            "nothing to paste (the folders are empty)".into()
        });
    }

    let dest = client.service.blob_container_client(dest_container);
    let dest = &dest;
    let results: Vec<azure_core::Result<RenameItem>> = futures::stream::iter(pairs)
        .map(|(from, to)| async move {
            let exists = dest.blob_client(to.trim_end_matches('/')).exists().await?;
            Ok(RenameItem { from, to, exists })
        })
        .buffered(BULK_PARALLEL)
        .collect()
        .await;
    let items = results.into_iter().collect::<azure_core::Result<Vec<_>>>()?;
    if atomic_move {
        if let Some(it) = items.iter().find(|i| i.exists && i.from.ends_with('/')) {
            return Err(OpError::Invalid(format!("a file or folder named {} already exists here", leaf(&it.to))));
        }
    }
    Ok(items)
}

/// Run a planned paste. Copy: server-side copy of each item. Move: atomic
/// rename within one hierarchical-namespace container, otherwise copy then
/// delete the source; on HNS accounts the emptied source `folders` are then
/// removed too, unless one of their files failed.
pub async fn run_paste(
    client: &AccountClient,
    src_container: &str,
    dest_container: &str,
    items: Vec<RenameItem>,
    folders: &[String],
    mode: PasteMode,
) -> BulkResult {
    // Only a move depends on the namespace (atomic rename, then removing the
    // emptied source folders); a copy is blob by blob either way.
    let hns = match mode {
        PasteMode::Copy => false,
        PasteMode::Move => match client.is_hns(src_container).await {
            Ok(h) => h,
            Err(e) => return BulkResult::all_failed(items.into_iter().map(|it| it.from), &e),
        },
    };
    if mode == PasteMode::Move && hns && src_container == dest_container {
        return run_renames(client, src_container, items).await;
    }
    let mut out = run_each(items, |it| async move {
        let r = match mode {
            PasteMode::Move => move_blob(client, src_container, &it.from, dest_container, &it.to).await,
            PasteMode::Copy => copy_blob_between(client, src_container, &it.from, dest_container, &it.to).await,
        };
        (it.from, r)
    })
    .await;
    if mode == PasteMode::Move && hns {
        for f in folders {
            if out.failed.iter().any(|x| x.name.starts_with(f.as_str())) {
                continue;
            }
            if let Err(e) = dfs::delete_path(client, src_container, f, true).await {
                let error = format!("files moved, but the original folder could not be removed: {e}");
                out.failed.push(BulkFailure::new(f.clone(), error, &e));
            }
        }
    }
    out.sort_failures();
    out
}

// ---------- folders and containers ----------

/// Name of the empty placeholder blob that makes a virtual folder visible.
pub const FOLDER_PLACEHOLDER: &str = ".keep";

/// Create a folder; returns the new folder prefix. Hierarchical namespace:
/// a real directory. Flat namespace: `<parent><name>/.keep` placeholder.
pub async fn create_folder(client: &AccountClient, container: &str, parent: &str, name: &str) -> Result<String, OpError> {
    validate_segment(name)?;
    let prefix = format!("{parent}{}/", name.trim());
    if client.is_hns(container).await? {
        return match dfs::create_directory(client, container, &prefix).await {
            Ok(()) => Ok(prefix),
            Err(e) if e.http_status() == Some(azure_core::http::StatusCode::Conflict)
                || e.http_status() == Some(azure_core::http::StatusCode::PreconditionFailed) =>
            {
                Err(OpError::Invalid(format!("a file or folder named {} already exists", name.trim())))
            }
            Err(e) => Err(e.into()),
        };
    }
    let blob = client.service.blob_container_client(container).blob_client(&format!("{prefix}{FOLDER_PLACEHOLDER}"));
    if blob.exists().await? {
        return Err(OpError::Invalid(format!("folder {} already exists", name.trim())));
    }
    blob.upload(RequestContent::from(Vec::<u8>::new()), None).await?;
    Ok(prefix)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn err(kind: ErrorKind, msg: &str) -> azure_core::Error {
        azure_core::Error::with_message(kind, msg.to_string())
    }

    #[tokio::test]
    async fn run_each_counts_and_sorts_failures() {
        let names = vec!["c", "a", "b", "d"];
        let out = run_each(names, |n| async move {
            let r = match n {
                "a" => Err(err(ErrorKind::Credential, "expired")),
                "c" => Err(err(ErrorKind::Other, "boom")),
                _ => Ok(()),
            };
            (n.to_string(), r)
        })
        .await;
        assert_eq!(out.succeeded, 2);
        let failed: Vec<_> = out.failed.iter().map(|f| (f.name.as_str(), f.auth)).collect();
        assert_eq!(failed, [("a", true), ("c", false)]);
        assert_eq!(out.failed[1].error, err(ErrorKind::Other, "boom").to_string());
    }

    /// An Entra session that can no longer get tokens.
    #[derive(Debug)]
    struct ExpiredSession;

    #[async_trait::async_trait]
    impl azure_core::credentials::TokenCredential for ExpiredSession {
        async fn get_token(
            &self,
            _scopes: &[&str],
            _options: Option<azure_core::credentials::TokenRequestOptions<'_>>,
        ) -> azure_core::Result<azure_core::credentials::AccessToken> {
            Err(err(ErrorKind::Credential, "session expired"))
        }
    }

    fn expired_client() -> AccountClient {
        // Never contacted: the token is asked for before anything is sent.
        let url = url::Url::parse("https://acct.blob.core.windows.net/").unwrap();
        crate::client_from_entra(url, std::sync::Arc::new(ExpiredSession)).unwrap()
    }

    fn assert_sign_in(r: Result<impl std::fmt::Debug, OpError>) {
        match r {
            // The kind is what makes the app ask for sign-in (the pipeline's
            // retry layer replaces the message, as for every Azure call).
            Err(OpError::Storage(e)) => assert_eq!(*e.kind(), ErrorKind::Credential, "{e}"),
            other => panic!("expected a credential error, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn planning_keeps_an_expired_sign_in_recognisable() {
        let c = expired_client();
        assert_sign_in(plan_rename(&c, "box", "a.txt", "b.txt").await);
        assert_sign_in(plan_paste(&c, "box", &["a.txt".into()], &[], "box", "dir/", PasteMode::Move).await);
        assert_sign_in(create_folder(&c, "box", "", "new").await);
    }

    #[tokio::test]
    async fn invalid_requests_stay_invalid_with_the_same_text() {
        let c = expired_client();
        match plan_rename(&c, "box", "a.txt", "a/b").await {
            Err(e @ OpError::Invalid(_)) => assert_eq!(e.to_string(), "name cannot contain / or \\"),
            other => panic!("expected invalid, got {other:?}"),
        }
    }

    #[test]
    fn all_failed_reports_every_item_with_the_error_kind() {
        let out = BulkResult::all_failed(["b".to_string(), "a".to_string()], &err(ErrorKind::Credential, "expired"));
        assert_eq!(out.succeeded, 0);
        assert_eq!(out.failed.iter().map(|f| (f.name.as_str(), f.auth)).collect::<Vec<_>>(), [("a", true), ("b", true)]);
    }

    #[test]
    fn merge_keeps_failures_sorted() {
        let mut a = BulkResult::default();
        a.record("z".into(), Ok(()));
        a.record("m".into(), Err(err(ErrorKind::Other, "x")));
        let mut b = BulkResult::default();
        b.record("b".into(), Err(err(ErrorKind::Other, "y")));
        b.record("q".into(), Ok(()));
        a.merge(b);
        assert_eq!(a.succeeded, 2);
        assert_eq!(a.failed.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["b", "m"]);
    }

    #[test]
    fn copy_names() {
        assert_eq!(copy_name("report.pdf", 1), "report copy.pdf");
        assert_eq!(copy_name("report.pdf", 2), "report copy 2.pdf");
        assert_eq!(copy_name("archive.tar.gz", 1), "archive.tar copy.gz");
        assert_eq!(copy_name("README", 1), "README copy");
        assert_eq!(copy_name(".env", 3), ".env copy 3");
        assert_eq!(copy_name("Photos/", 1), "Photos copy/");
        assert_eq!(copy_name("v1.2/", 2), "v1.2 copy 2/");
    }

    #[test]
    fn leaf_and_parent() {
        assert_eq!((leaf("a/b/c.txt"), parent("a/b/c.txt")), ("c.txt", "a/b/"));
        assert_eq!((leaf("a/b/"), parent("a/b/")), ("b", "a/"));
        assert_eq!((leaf("c.txt"), parent("c.txt")), ("c.txt", ""));
        assert_eq!((leaf("top/"), parent("top/")), ("top", ""));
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

    #[test]
    fn segments() {
        assert!(validate_segment("report 2024.pdf").is_ok());
        for bad in ["", "  ", "a/b", "a\\b", ".", ".."] {
            assert!(validate_segment(bad).is_err(), "{bad:?}");
        }
    }
}
