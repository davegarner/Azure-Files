//! Folder listings: the provider-neutral shapes, plus the work that is the
//! same for every backend (recursive listing, existence checks, totals).

use std::collections::HashSet;

use futures::StreamExt;
use serde::Serialize;

use crate::storage::{Result, Storage};

/// One file-like blob.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlobEntry {
    /// Full blob name, e.g. `photos/2024/a.jpg`.
    pub name: String,
    pub size: u64,
    /// Milliseconds since Unix epoch.
    pub last_modified_ms: Option<i64>,
    pub content_type: Option<String>,
    pub access_tier: Option<String>,
    /// Soft-deleted (only listed when `include_deleted`).
    pub deleted: bool,
    /// Days until a soft-deleted blob is purged by the service.
    pub remaining_retention_days: Option<u32>,
    /// Hierarchical-namespace directory (metadata `hdi_isfolder=true`).
    /// Only detected when the listing requested metadata.
    pub is_directory: bool,
}

/// One page of a folder listing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListPage {
    /// Virtual sub-folders, full prefix ending in `/`, e.g. `photos/2024/`.
    pub folders: Vec<String>,
    pub blobs: Vec<BlobEntry>,
    /// Pass back as `marker` for the next page; `None` when complete.
    pub next_marker: Option<String>,
}

/// Every blob under `prefix` (recursive). With `include_deleted`, soft-deleted
/// blobs are included and flagged. On hierarchical-namespace accounts the
/// result includes directory entries, flagged `is_directory`.
pub async fn list_flat(
    s: &dyn Storage,
    container: &str,
    prefix: &str,
    include_deleted: bool,
) -> Result<Vec<BlobEntry>> {
    let mut out = Vec::new();
    let mut marker: Option<String> = None;
    loop {
        let page = s.list_flat_page(container, prefix, include_deleted, marker.as_deref(), None).await?;
        out.extend(page.blobs);
        match page.next_marker {
            Some(m) => marker = Some(m),
            None => return Ok(out),
        }
    }
}

/// Below this many names, one HEAD each is cheaper than listing a folder of
/// unknown size.
const HEAD_ONLY_BELOW: usize = 50;
/// Listing budget: one page (up to 5000 blobs) per this many names asked about.
const NAMES_PER_LISTED_PAGE: usize = 1000;
/// HEAD requests in flight when names are checked one by one.
const HEADS_IN_FLIGHT: usize = 8;

/// Which of `names` exist as live blobs (or, on hierarchical-namespace
/// accounts, directories) in `container`: the same answer as one HEAD per
/// name, in far fewer requests for large batches.
///
/// Many names: list the deepest folder containing them all, a page budget
/// at a time, and look them up. Names the budget didn't reach (a huge
/// destination folder), or every name if listing fails (e.g. a SAS that can
/// read but not list), are then checked one by one, so this is never worse
/// than checking each name.
pub async fn existing_names(s: &dyn Storage, container: &str, names: &[String]) -> Result<HashSet<String>> {
    let budget = (names.len() / NAMES_PER_LISTED_PAGE).max(1) as u32;
    existing_names_with(s, container, names, budget, None).await
}

/// [`existing_names`] with an explicit page budget and page size (tests).
#[doc(hidden)]
pub async fn existing_names_with(
    s: &dyn Storage,
    container: &str,
    names: &[String],
    max_pages: u32,
    page_size: Option<u32>,
) -> Result<HashSet<String>> {
    let wanted: HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut found: HashSet<String> = HashSet::new();
    if wanted.len() >= HEAD_ONLY_BELOW {
        let prefix = common_folder(names);
        let mut marker: Option<String> = None;
        for _ in 0..max_pages {
            let Ok(page) = s.list_flat_page(container, prefix, false, marker.as_deref(), page_size).await else {
                break; // can't list here: check each name instead
            };
            found.extend(page.blobs.into_iter().filter(|b| wanted.contains(b.name.as_str())).map(|b| b.name));
            match page.next_marker {
                Some(m) => marker = Some(m),
                // Listed everything under the folder: names not seen don't exist.
                None => return Ok(found),
            }
        }
    }
    // Owned names: borrowed ones trip a compiler limitation (Send) in callers.
    let unresolved: Vec<String> = wanted.into_iter().filter(|n| !found.contains(*n)).map(str::to_owned).collect();
    let checks: Vec<Result<Option<String>>> = futures::stream::iter(unresolved)
        .map(|n| async move {
            let exists = s.exists(container, &n).await?;
            Ok(exists.then_some(n))
        })
        .buffer_unordered(HEADS_IN_FLIGHT)
        .collect()
        .await;
    for c in checks {
        found.extend(c?);
    }
    Ok(found)
}

/// Deepest folder prefix shared by every name: ["a/b/x", "a/b/c/y"] -> "a/b/".
fn common_folder(names: &[String]) -> &str {
    let Some(first) = names.first() else { return "" };
    let mut len = first.len();
    for n in &names[1..] {
        len = first.bytes().zip(n.bytes()).take(len).take_while(|(a, b)| a == b).count();
    }
    // Cut at a '/' (one byte), never inside a multi-byte character.
    first.as_bytes()[..len].iter().rposition(|&b| b == b'/').map_or("", |i| &first[..=i])
}

/// Totals for everything under a folder prefix (recursive).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderStats {
    /// Files (not counting hierarchical-namespace directory entries).
    pub files: u64,
    /// Sum of file sizes in bytes.
    pub bytes: u64,
    /// Newest file modification, milliseconds since Unix epoch.
    pub last_modified_ms: Option<i64>,
    /// Counting stopped at the limit; `files` and `bytes` are lower bounds.
    pub truncated: bool,
}

impl FolderStats {
    fn add(&mut self, b: &BlobEntry) {
        // A name ending in "/" is a folder marker (S3 consoles create them).
        if b.is_directory || b.deleted || b.name.ends_with('/') {
            return;
        }
        self.files += 1;
        self.bytes = self.bytes.saturating_add(b.size);
        if let Some(t) = b.last_modified_ms {
            self.last_modified_ms = Some(self.last_modified_ms.map_or(t, |cur| cur.max(t)));
        }
    }
}

/// Count files and bytes under `prefix`, reading at most `max_pages` pages of
/// 5000 blobs; beyond that the result is flagged `truncated`.
pub async fn folder_stats(
    s: &dyn Storage,
    container: &str,
    prefix: &str,
    max_pages: u32,
) -> Result<FolderStats> {
    let mut stats = FolderStats::default();
    let mut marker: Option<String> = None;
    for _ in 0..max_pages {
        let page = s.list_flat_page(container, prefix, false, marker.as_deref(), None).await?;
        page.blobs.iter().for_each(|b| stats.add(b));
        match page.next_marker {
            Some(m) => marker = Some(m),
            None => return Ok(stats),
        }
    }
    stats.truncated = true;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_folder_cuts_at_a_slash() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(common_folder(&v(&["a/b/x", "a/b/c/y"])), "a/b/");
        assert_eq!(common_folder(&v(&["a/bx", "a/by"])), "a/");
        assert_eq!(common_folder(&v(&["x", "y"])), "");
        assert_eq!(common_folder(&v(&["only/one.txt"])), "only/");
        assert_eq!(common_folder(&v(&[])), "");
        // Names that diverge inside a multi-byte character must not panic.
        assert_eq!(common_folder(&v(&["d/é.txt", "d/è.txt"])), "d/");
    }

    #[test]
    fn folder_stats_skips_directories_and_deleted() {
        let entry = |name: &str, size: u64, ms: Option<i64>, dir: bool, deleted: bool| BlobEntry {
            name: name.into(),
            size,
            last_modified_ms: ms,
            content_type: None,
            access_tier: None,
            deleted,
            remaining_retention_days: None,
            is_directory: dir,
        };
        let mut s = FolderStats::default();
        s.add(&entry("a/sub", 0, Some(9_000), true, false));
        s.add(&entry("a/x.txt", 100, Some(2_000), false, false));
        s.add(&entry("a/y.txt", 50, Some(5_000), false, false));
        s.add(&entry("a/z.txt", 0, None, false, false));
        s.add(&entry("a/gone.txt", 999, Some(8_000), false, true));
        s.add(&entry("a/marker/", 0, Some(9_500), false, false));
        assert_eq!(s, FolderStats { files: 3, bytes: 150, last_modified_ms: Some(5_000), truncated: false });
    }

}
