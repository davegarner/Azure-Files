//! The provider-neutral data that crosses the [`Storage`](super::Storage)
//! interface.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use serde::Serialize;

use super::TransferError;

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

/// Whether deletes are recoverable, and for how long.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletePolicy {
    /// False when the policy could not be read (e.g. an Entra user without
    /// permission to read service properties); other fields are then unset.
    pub known: bool,
    pub soft_delete_enabled: bool,
    pub retention_days: Option<u32>,
    pub allow_permanent_delete: bool,
    /// Deleted items go to the service's own recycle bin: recoverable there,
    /// though not from this app.
    pub recycle_bin: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurgeOutcome {
    /// Soft-deleted snapshots/versions permanently removed.
    pub purged: u32,
    /// The base blob is soft-deleted and the service cannot purge it early.
    pub base_still_soft_deleted: bool,
}

/// What a permanent delete removed.
/// What the Properties dialog shows for one blob. Backends fill in what
/// they have.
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
    pub metadata: BTreeMap<String, String>,
}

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

pub(crate) fn check(cancel: &CancelToken) -> Result<(), TransferError> {
    if cancel.is_cancelled() { Err(TransferError::Cancelled) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_token() {
        let t = CancelToken::new();
        let t2 = t.clone();
        assert!(!t.is_cancelled());
        t2.cancel();
        assert!(matches!(check(&t), Err(TransferError::Cancelled)));
    }
}
