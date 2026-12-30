//! What the user can do to files and folders, written once for every
//! backend: bulk delete / restore / permanent delete, rename, paste (copy or
//! move), duplicate, new folder, share links, access tiers. Each plans against [`Storage`] and adapts to
//! whether the backend has real folders.

use std::future::Future;

use futures::StreamExt;
use serde::Serialize;

use crate::{
    listing::{existing_names, list_flat},
    storage::{self, DetailRules, DetailsChange, ErrorKind, LinkRequest, PurgeOutcome, ShareLink, Storage, StorageError, MAX_TAGS},
};

/// Concurrent requests for bulk operations.
pub const BULK_PARALLEL: usize = 8;

/// Blob names targeted by an action: `blobs` plus everything under each
/// folder prefix. `deleted` selects soft-deleted (true) or live (false) blobs.
pub async fn expand_targets(
    s: &dyn Storage,
    container: &str,
    blobs: &[String],
    folders: &[String],
    deleted: bool,
) -> storage::Result<Vec<String>> {
    let mut names: Vec<String> = blobs.to_vec();
    for f in folders {
        let entries = list_flat(s, container, f, deleted).await?;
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
    s: &dyn Storage,
    container: &str,
    blobs: &[String],
    folders: &[String],
) -> storage::Result<BulkResult> {
    if !s.has_real_folders(container).await? {
        let names = expand_targets(s, container, blobs, folders, false).await?;
        return Ok(bulk(s, container, names, BulkAction::Delete).await);
    }
    let mut out = bulk(s, container, blobs.to_vec(), BulkAction::Delete).await;
    let dirs = bulk_each(folders.to_vec(), |f| async move {
        let r = s.delete_directory(container, &f).await;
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
    pub(crate) fn new(name: String, error: String, e: &StorageError) -> Self {
        Self { name, error, auth: e.is_auth() }
    }

    fn from_error(name: String, e: &StorageError) -> Self {
        Self::new(name, e.to_string(), e)
    }
}

impl BulkResult {
    /// Count one item's outcome.
    fn record(&mut self, name: String, r: storage::Result<()>) {
        match r {
            Ok(()) => self.succeeded += 1,
            Err(e) => self.failed.push(BulkFailure::from_error(name, &e)),
        }
    }

    /// Every item failed with the same error (e.g. the account couldn't be checked).
    fn all_failed(names: impl IntoIterator<Item = String>, e: &StorageError) -> Self {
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

    pub(crate) fn sort_failures(&mut self) {
        self.failed.sort_by(|a, b| a.name.cmp(&b.name));
    }
}

/// Run `op` on every item, `BULK_PARALLEL` at a time, never stopping early.
/// Returns what each call did, in no particular order.
pub(crate) async fn run_each<T, F, Fut>(items: Vec<T>, op: F) -> Vec<Fut::Output>
where
    F: FnMut(T) -> Fut,
    Fut: Future,
{
    futures::stream::iter(items).map(op).buffer_unordered(BULK_PARALLEL).collect().await
}

/// [`run_each`] for calls that return the item's name and outcome. Failures
/// are sorted by name.
async fn bulk_each<T, F, Fut>(items: Vec<T>, op: F) -> BulkResult
where
    F: FnMut(T) -> Fut,
    Fut: Future<Output = (String, storage::Result<()>)>,
{
    let mut out = BulkResult::default();
    for (name, r) in run_each(items, op).await {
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
pub async fn bulk(s: &dyn Storage, container: &str, names: Vec<String>, action: BulkAction) -> BulkResult {
    let results: Vec<(String, storage::Result<Option<PurgeOutcome>>)> = futures::stream::iter(names)
        .map(|name| async move {
            let r = match action {
                BulkAction::Delete => s.delete(container, &name).await.map(|_| None),
                BulkAction::Restore => s.undelete(container, &name).await.map(|_| None),
                BulkAction::Purge => s.purge(container, &name).await.map(Some),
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

// ---------- share links / access tiers ----------

const DAY_SECS: u64 = 86_400;

/// Make a link to read `name` (a folder if it ends in `/`), if the account
/// can make the kind asked for.
pub async fn share_link(s: &dyn Storage, container: &str, name: &str, request: &LinkRequest) -> Result<ShareLink, OpError> {
    let features = s.features();
    let Some(rules) = features.share_links else {
        return Err(OpError::Invalid(features.no_links_reason.unwrap_or_else(|| "this account can't make links".into())));
    };
    if name.is_empty() || (name.ends_with('/') && !rules.folders) {
        return Err("only files can be shared from this account".into());
    }
    if request.organization && !rules.organization {
        return Err("this account can't limit links to an organisation".into());
    }
    let secs = request.lifetime.as_secs();
    if secs == 0 {
        return Err("the link has to last a while".into());
    }
    if let Some(days) = rules.max_days.filter(|d| secs > u64::from(*d) * DAY_SECS) {
        return Err(format!("links from this account can last at most {days} days").into());
    }
    Ok(s.share_link(container, name, request).await?)
}

/// Move files, and every file under `folders`, to another access tier.
pub async fn set_tier(
    s: &dyn Storage,
    container: &str,
    blobs: &[String],
    folders: &[String],
    tier: &str,
) -> Result<BulkResult, OpError> {
    if !s.features().tiers.iter().any(|t| t == tier) {
        return Err(format!("this account has no access tier called {tier}").into());
    }
    let names = expand_targets(s, container, blobs, folders, false).await?;
    Ok(bulk_each(names, |name| async move {
        let r = s.set_tier(container, &name, tier).await;
        (name, r)
    })
    .await)
}

// ---------- details ----------

/// Change headers, metadata and tags of files, and of every file under
/// `folders`. What `change` doesn't mention stays as it is.
pub async fn set_details(
    s: &dyn Storage,
    container: &str,
    blobs: &[String],
    folders: &[String],
    mut change: DetailsChange,
) -> Result<BulkResult, OpError> {
    let Some(rules) = s.features().details else {
        return Err("this account's files have no details to edit".into());
    };
    // Sent as header names, which have no upper case.
    change.metadata = change.metadata.into_iter().map(|(k, v)| (k.trim().to_lowercase(), v)).collect();
    check_details(&change, rules)?;
    if change.is_empty() {
        return Err("nothing to change".into());
    }
    let names = expand_targets(s, container, blobs, folders, false).await?;
    let change = &change;
    Ok(bulk_each(names, |name| async move {
        let r = s.set_details(container, &name, change).await;
        (name, r)
    })
    .await)
}

fn check_details(change: &DetailsChange, rules: DetailRules) -> Result<(), String> {
    // They travel in HTTP headers.
    let plain = |v: &str| v.bytes().all(|b| (b' '..=b'~').contains(&b));
    let h = &change.headers;
    for v in [&h.content_type, &h.content_encoding, &h.content_language, &h.content_disposition, &h.cache_control].into_iter().flatten() {
        if !plain(v) {
            return Err(format!("“{v}” contains characters that can't be used here; only plain English letters, digits and signs can"));
        }
    }
    for (name, value) in &change.metadata {
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || (c == '-' && !rules.metadata_words);
        if name.is_empty() || !name.chars().all(word) || (rules.metadata_words && name.starts_with(|c: char| c.is_ascii_digit())) {
            let signs = if rules.metadata_words { "and _, and can't start with a digit" } else { "- and _" };
            return Err(format!("“{name}” can't be a metadata name: use only English letters, digits {signs}"));
        }
        if value.as_deref().is_some_and(|v| !plain(v)) {
            return Err(format!("the value of “{name}” contains characters metadata can't hold; only plain English letters, digits and signs can"));
        }
    }
    if change.tags.keys().any(|k| k.trim().is_empty()) {
        return Err("a tag needs a name".into());
    }
    if change.tags.values().filter(|v| v.is_some()).count() > MAX_TAGS {
        return Err(format!("a file can have at most {MAX_TAGS} tags"));
    }
    Ok(())
}

// ---------- rename / copy ----------

/// Copy `from` to `to`, then delete `from`. If the delete fails after a good
/// copy, the error says so: the data then exists under both names.
pub(crate) async fn move_blob(
    s: &dyn Storage,
    src_container: &str,
    from: &str,
    dest_container: &str,
    to: &str,
) -> storage::Result<()> {
    s.copy(src_container, from, dest_container, to).await?;
    s.delete(src_container, from)
        .await
        .map_err(|e| StorageError::other(format!("copied to {to} but could not delete the original: {e}")))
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
    /// The backend failed; kept whole so callers can tell an expired sign-in apart.
    Storage(StorageError),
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

impl From<StorageError> for OpError {
    fn from(e: StorageError) -> Self {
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
    s: &dyn Storage,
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
    if s.has_real_folders(container).await? {
        let dest = target.trim_end_matches('/');
        let exists = s.exists(container, dest).await?;
        if exists && is_folder {
            return Err(OpError::Invalid(format!("a file or folder named {new_name} already exists here")));
        }
        return Ok(vec![RenameItem { from: from.to_string(), to: target, exists }]);
    }

    let pairs: Vec<(String, String)> = if is_folder {
        list_flat(s, container, from, false)
            .await?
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

    let targets: Vec<String> = pairs.iter().map(|(_, to)| to.clone()).collect();
    let existing = existing_names(s, container, &targets).await?;
    Ok(pairs.into_iter().map(|(from, to)| RenameItem { exists: existing.contains(&to), from, to }).collect())
}

/// Flat namespace: copy each item then delete its source (a failed delete
/// after a good copy is reported; the data then exists under both names).
/// Hierarchical namespace: atomic DFS rename (overwrites only items the user
/// confirmed, i.e. `exists == true`).
pub async fn run_renames(s: &dyn Storage, container: &str, items: Vec<RenameItem>) -> BulkResult {
    let hns = match s.has_real_folders(container).await {
        Ok(h) => h,
        Err(e) => return BulkResult::all_failed(items.into_iter().map(|it| it.from), &e),
    };
    bulk_each(items, |it| async move {
        let r = if hns {
            s.rename_path(container, &it.from, &it.to, it.exists).await
        } else {
            move_blob(s, container, &it.from, container, &it.to).await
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
pub(crate) fn leaf(key: &str) -> &str {
    let t = key.trim_end_matches('/');
    t.rsplit('/').next().unwrap_or(t)
}

/// Folder containing `key`: "a/b/c.txt" -> "a/b/", "a/b/" -> "a/", "c" -> "".
pub(crate) fn parent(key: &str) -> &str {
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
async fn name_taken(s: &dyn Storage, container: &str, key: &str) -> storage::Result<bool> {
    if s.exists(container, key.trim_end_matches('/')).await? {
        return Ok(true);
    }
    if key.ends_with('/') {
        let page = s.list_folder(container, key, None, 1, false).await?;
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
    s: &dyn Storage,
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
        && s.has_real_folders(src_container).await?;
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
                if !name_taken(s, dest_container, &candidate).await? {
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
            for e in list_flat(s, src_container, key, false).await? {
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

    // A folder target ("x/") exists if a blob or directory named "x" does.
    let targets: Vec<String> = pairs.iter().map(|(_, to)| to.trim_end_matches('/').to_string()).collect();
    let existing = existing_names(s, dest_container, &targets).await?;
    let items: Vec<RenameItem> = pairs
        .into_iter()
        .map(|(from, to)| RenameItem { exists: existing.contains(to.trim_end_matches('/')), from, to })
        .collect();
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
    s: &dyn Storage,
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
        PasteMode::Move => match s.has_real_folders(src_container).await {
            Ok(h) => h,
            Err(e) => return BulkResult::all_failed(items.into_iter().map(|it| it.from), &e),
        },
    };
    if mode == PasteMode::Move && hns && src_container == dest_container {
        return run_renames(s, src_container, items).await;
    }
    let mut out = bulk_each(items, |it| async move {
        let r = match mode {
            PasteMode::Move => move_blob(s, src_container, &it.from, dest_container, &it.to).await,
            PasteMode::Copy => s.copy(src_container, &it.from, dest_container, &it.to).await,
        };
        (it.from, r)
    })
    .await;
    if mode == PasteMode::Move && hns {
        for f in folders {
            if out.failed.iter().any(|x| x.name.starts_with(f.as_str())) {
                continue;
            }
            if let Err(e) = s.delete_directory(src_container, f).await {
                let error = format!("files moved, but the original folder could not be removed: {e}");
                out.failed.push(BulkFailure::new(f.clone(), error, &e));
            }
        }
    }
    out.sort_failures();
    out
}

// ---------- folders ----------

/// Name of the empty placeholder blob that makes a virtual folder visible.
pub const FOLDER_PLACEHOLDER: &str = ".keep";

/// Create a folder; returns the new folder prefix. Hierarchical namespace:
/// a real directory. Flat namespace: `<parent><name>/.keep` placeholder.
pub async fn create_folder(s: &dyn Storage, container: &str, parent: &str, name: &str) -> Result<String, OpError> {
    validate_segment(name)?;
    let prefix = format!("{parent}{}/", name.trim());
    if s.has_real_folders(container).await? {
        return match s.create_directory(container, &prefix).await {
            Ok(()) => Ok(prefix),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                Err(OpError::Invalid(format!("a file or folder named {} already exists", name.trim())))
            }
            Err(e) => Err(e.into()),
        };
    }
    let placeholder = format!("{prefix}{FOLDER_PLACEHOLDER}");
    if s.exists(container, &placeholder).await? {
        return Err(OpError::Invalid(format!("folder {} already exists", name.trim())));
    }
    s.create_empty_file(container, &placeholder).await?;
    Ok(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::backends::azure::client::AccountClient;

    fn err(kind: ErrorKind, msg: &str) -> StorageError {
        StorageError::new(kind, msg)
    }

    #[tokio::test]
    async fn bulk_each_counts_and_sorts_failures() {
        let names = vec!["c", "a", "b", "d"];
        let out = bulk_each(names, |n| async move {
            let r = match n {
                "a" => Err(err(ErrorKind::Auth, "expired")),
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
            Err(azure_core::Error::with_message(azure_core::error::ErrorKind::Credential, "session expired"))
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
            Err(OpError::Storage(e)) => assert_eq!(e.kind(), ErrorKind::Auth, "{e}"),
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
    fn details_are_checked() {
        let change = |name: &str, value: &str| DetailsChange {
            metadata: [(name.to_string(), Some(value.to_string()))].into(),
            ..Default::default()
        };
        let (azure, s3) = (DetailRules { metadata_words: true, hint: "" }, DetailRules { metadata_words: false, hint: "" });
        assert!(check_details(&change("project_1", "a b"), azure).is_ok());
        assert!(check_details(&change("cost-centre", "x"), s3).is_ok());
        for bad in ["", "a b", "1a", "cost-centre", "é"] {
            assert!(check_details(&change(bad, "x"), azure).is_err(), "{bad}");
        }
        assert!(check_details(&change("a", "é"), s3).is_err());
        assert!(check_details(&change("a", "x\ny"), s3).is_err());
    }

    #[test]
    fn all_failed_reports_every_item_with_the_error_kind() {
        let out = BulkResult::all_failed(["b".to_string(), "a".to_string()], &err(ErrorKind::Auth, "expired"));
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
    fn segments() {
        assert!(validate_segment("report 2024.pdf").is_ok());
        for bad in ["", "  ", "a/b", "a\\b", ".", ".."] {
            assert!(validate_segment(bad).is_err(), "{bad:?}");
        }
    }
}
