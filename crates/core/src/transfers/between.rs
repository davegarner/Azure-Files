//! Copying and moving files from one account to another, which may be of
//! different kinds. Services can't copy to each other, so each file is
//! downloaded to a temporary file here and uploaded again.

use std::{
    collections::HashSet,
    path::Path,
    sync::Arc,
};

use futures::StreamExt;
use serde::{Deserialize, Serialize};

use super::{resume_download, resume_upload, Checkpoint, Progress, ReportFn};
use crate::{
    accounts::new_account_id,
    listing::{existing_names, list_flat},
    ops::{OpError, PasteMode},
    storage::{check, BlobProperties, CancelToken, ErrorKind, Storage, StorageError, TransferError},
};

/// Existence checks in flight at a time.
const CHECKS_IN_FLIGHT: usize = 8;

/// One file to copy, as planned here and confirmed by the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BetweenItem {
    pub from: String,
    pub to: String,
    pub size: u64,
    /// Destination already exists.
    #[serde(default)]
    pub exists: bool,
}

/// A container in a connected account.
#[derive(Clone, Copy)]
pub struct Side<'a> {
    pub storage: &'a dyn Storage,
    pub container: &'a str,
}

/// Plan copying `files` (name and size) and everything under `folders`
/// (prefixes ending in "/") into `dest_prefix`. Items keep their names.
/// Folders without files are not copied.
pub async fn plan_between(
    src: Side<'_>,
    files: Vec<(String, u64)>,
    folders: &[String],
    dest: Side<'_>,
    dest_prefix: &str,
) -> Result<Vec<BetweenItem>, OpError> {
    let real_folders = dest.storage.has_real_folders(dest.container).await?;
    let mut items: Vec<BetweenItem> = Vec::new();
    let mut add = |from: String, base: usize, size: u64| {
        let to = format!("{dest_prefix}{}", &from[base..]);
        items.push(BetweenItem { from, to, size, exists: false });
    };
    // Length of everything before the item's own name.
    let parent_len = |key: &str| key.trim_end_matches('/').rfind('/').map_or(0, |i| i + 1);
    for (name, size) in files {
        let base = parent_len(&name);
        add(name, base, size);
    }
    for folder in folders {
        let base = parent_len(folder);
        for b in list_flat(src.storage, src.container, folder, false).await? {
            // A placeholder only keeps a folder visible where folders aren't real.
            let placeholder = real_folders && b.size == 0 && b.name.ends_with("/.keep");
            if !b.is_directory && !b.name.ends_with('/') && !placeholder {
                add(b.name, base, b.size);
            }
        }
    }
    if items.is_empty() {
        return Err("nothing to copy (the folders are empty)".into());
    }

    let targets: Vec<String> = items.iter().map(|i| i.to.clone()).collect();
    let existing = if dest.storage.ignores_case() {
        let mut seen = HashSet::new();
        if let Some(clash) = targets.iter().find(|t| !seen.insert(t.to_lowercase())) {
            return Err(OpError::Invalid(format!(
                "two files would both be saved as {clash}: their names differ only in upper and lower case, which the destination treats as the same"
            )));
        }
        existing_ignoring_case(dest, targets).await?
    } else {
        existing_names(dest.storage, dest.container, &targets).await?
    };
    for i in &mut items {
        i.exists = existing.contains(&i.to);
    }
    Ok(items)
}

/// Ask about each name: a listing would show "A.txt" when "a.txt" was meant.
async fn existing_ignoring_case(side: Side<'_>, names: Vec<String>) -> Result<HashSet<String>, StorageError> {
    let checks: Vec<Result<Option<String>, StorageError>> = futures::stream::iter(names)
        .map(|n| async move { Ok(side.storage.exists(side.container, &n).await?.then_some(n)) })
        .buffer_unordered(CHECKS_IN_FLIGHT)
        .collect()
        .await;
    let mut found = HashSet::new();
    for c in checks {
        found.extend(c?);
    }
    Ok(found)
}

/// How a copy went.
#[derive(Debug, PartialEq, Eq)]
pub struct Copied {
    pub bytes: u64,
    /// A move that copied the file but left the original, and why.
    pub kept_original: Option<String>,
}

/// Copy `from` to `to` through a temporary file in `temp_dir`, overwriting
/// `to`. Each byte is moved twice; `report` counts it once. Dropped
/// connections are waited out; a copy that failed starts from the beginning.
///
/// A move deletes the original only when the copy has the right size and the
/// original did not change meanwhile. Otherwise both stay and
/// [`Copied::kept_original`] says why.
#[allow(clippy::too_many_arguments)]
pub async fn copy_between(
    src: Side<'_>,
    from: &str,
    dest: Side<'_>,
    to: &str,
    mode: PasteMode,
    temp_dir: &Path,
    report: ReportFn,
    cancel: &CancelToken,
) -> Result<Copied, TransferError> {
    check(cancel)?;
    let before = match mode {
        PasteMode::Move => Some(src.storage.properties(src.container, from).await?),
        PasteMode::Copy => None,
    };
    let dir = temp_dir.join(new_account_id());
    let temp = dir.join(temp_name(to));
    let copied = async {
        let down = halved(report.clone(), 0);
        let bytes = resume_download(src.storage, src.container, from, None, &temp, &Checkpoint::default(), down, cancel).await?;
        let sent = Checkpoint::default();
        let result = resume_upload(dest.storage, dest.container, to, &temp, &sent, halved(report, bytes), cancel).await;
        if result.is_err() {
            sent.discard_upload(dest.storage, dest.container, to).await;
        }
        result?;
        Ok::<u64, TransferError>(bytes)
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    let bytes = copied?;
    let kept_original = match before {
        Some(before) => remove_original(src, from, &before, dest, to, bytes, cancel).await.err(),
        None => None,
    };
    Ok(Copied { bytes, kept_original })
}

/// Delete `from` if its copy is good. The error says why it was kept.
async fn remove_original(
    src: Side<'_>,
    from: &str,
    before: &BlobProperties,
    dest: Side<'_>,
    to: &str,
    bytes: u64,
    cancel: &CancelToken,
) -> Result<(), String> {
    let kept = |why: String| format!("Copied, but the original was kept: {why}");
    if cancel.is_cancelled() {
        return Err(kept("the move was cancelled".into()));
    }
    let copy = dest.storage.properties(dest.container, to).await.map_err(|e| kept(format!("couldn't check the copy: {e}")))?;
    if copy.size != Some(bytes) {
        return Err(kept("the copy has a different size".into()));
    }
    let now = src.storage.properties(src.container, from).await.map_err(|e| kept(format!("couldn't check it: {e}")))?;
    // Two accounts in the app can lead to the same storage: deleting the
    // "original" would then delete the only file.
    if !now.url.is_empty() && now.url == copy.url {
        return Err(kept("both accounts lead to the same file".into()));
    }
    if (&now.etag, now.last_modified_ms, now.size) != (&before.etag, before.last_modified_ms, before.size) {
        return Err(kept("it changed while it was being copied".into()));
    }
    match src.storage.delete(src.container, from).await {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(kept(format!("couldn't delete it: {e}"))),
        _ => Ok(()),
    }
}

/// Name of the temporary file: only the extension matters (uploads take the
/// content type from it), so nothing else of the name reaches the disk.
fn temp_name(to: &str) -> String {
    let leaf = to.rsplit('/').next().unwrap_or(to);
    match leaf.rsplit_once('.') {
        Some((_, ext)) if (1..=10).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()) => {
            format!("file.{ext}")
        }
        _ => "file".into(),
    }
}

/// Reports half of what one direction moved, on top of the `before` bytes the
/// other direction did.
fn halved(report: ReportFn, before: u64) -> ReportFn {
    Arc::new(move |p| {
        report(match p {
            Progress::Done(n) => Progress::Done((before + n) / 2),
            Progress::Waiting => Progress::Waiting,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_names_keep_only_a_plain_extension() {
        assert_eq!(temp_name("a/b/photo.JPG"), "file.JPG");
        assert_eq!(temp_name("a.b/noext"), "file");
        assert_eq!(temp_name("x/evil.../../"), "file");
        assert_eq!(temp_name("x.a b"), "file");
    }

    #[test]
    fn progress_counts_each_byte_once() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let s = seen.clone();
        let report: ReportFn = Arc::new(move |p| s.lock().unwrap().push(p));
        halved(report.clone(), 0)(Progress::Done(7));
        halved(report.clone(), 7)(Progress::Waiting);
        halved(report, 7)(Progress::Done(7));
        assert_eq!(*seen.lock().unwrap(), [Progress::Done(3), Progress::Waiting, Progress::Done(7)]);
    }
}
