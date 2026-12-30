//! The provider-neutral data that crosses the [`Storage`](super::Storage)
//! interface.

use std::{
    collections::BTreeMap,
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};

use super::{ByteStream, TransferError};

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

/// What a permanent delete removed.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PurgeOutcome {
    /// Soft-deleted snapshots/versions permanently removed.
    pub purged: u32,
    /// The base blob is soft-deleted and the service cannot purge it early.
    pub base_still_soft_deleted: bool,
}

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
    /// Set while an archived file is on its way back to another tier.
    pub archive_status: Option<String>,
    pub lease_state: Option<String>,
    pub lease_status: Option<String>,
    pub server_encrypted: Option<bool>,
    pub version_id: Option<String>,
    pub metadata: BTreeMap<String, String>,
}

/// Abilities only some accounts have, so the app offers what will work.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Features {
    /// `None`: no share links; `no_links_reason` may say why.
    pub share_links: Option<LinkRules>,
    pub no_links_reason: Option<String>,
    /// Access tiers a file can be moved to; empty when it can't.
    pub tiers: Vec<String>,
    /// Earlier versions of a file can be listed, saved and restored (where
    /// the service keeps any).
    pub versions: bool,
    /// Headers, metadata and tags can be edited; `None` = they can't.
    pub details: Option<DetailRules>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailRules {
    /// Metadata names are like names in a program: no "-", no digit first.
    pub metadata_words: bool,
    /// What else happens when a file is edited, for the user to read.
    pub hint: &'static str,
}

/// Tags a file can have, at both Azure and S3.
pub const MAX_TAGS: usize = 10;

/// Sent along with the content to whoever reads the file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Headers {
    pub content_type: Option<String>,
    pub content_encoding: Option<String>,
    pub content_language: Option<String>,
    pub content_disposition: Option<String>,
    pub cache_control: Option<String>,
}

impl Headers {
    /// These with the ones in `change` replaced; an empty one is removed.
    pub fn with(self, change: &Headers) -> Headers {
        let pick = |old: Option<String>, new: &Option<String>| match new {
            None => old,
            Some(v) => Some(v.trim().to_string()).filter(|v| !v.is_empty()),
        };
        Headers {
            content_type: pick(self.content_type, &change.content_type),
            content_encoding: pick(self.content_encoding, &change.content_encoding),
            content_language: pick(self.content_language, &change.content_language),
            content_disposition: pick(self.content_disposition, &change.content_disposition),
            cache_control: pick(self.cache_control, &change.cache_control),
        }
    }
}

/// What of a file can be edited.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    pub headers: Headers,
    pub metadata: BTreeMap<String, String>,
    /// `None` when they can't be read; `no_tags_reason` says why.
    pub tags: Option<BTreeMap<String, String>>,
    pub no_tags_reason: Option<String>,
}

/// A change of [`Details`]; what it leaves out stays.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DetailsChange {
    /// `None` = leave, empty = remove.
    pub headers: Headers,
    /// `None` = remove.
    pub metadata: BTreeMap<String, Option<String>>,
    pub tags: BTreeMap<String, Option<String>>,
}

impl DetailsChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// `old` with `change` made to it, if that makes a difference.
pub fn changed(old: &BTreeMap<String, String>, change: &BTreeMap<String, Option<String>>) -> Option<BTreeMap<String, String>> {
    let mut new = old.clone();
    for (k, v) in change {
        match v {
            Some(v) => new.insert(k.trim().to_string(), v.trim().to_string()),
            None => new.remove(k.trim()),
        };
    }
    (new != *old).then_some(new)
}

/// What share links an account can make.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkRules {
    /// Longest life of a link; `None` = no limit.
    pub max_days: Option<u32>,
    /// Folders can be shared too, not only files.
    pub folders: bool,
    /// Links can be limited to signed-in people of the same organisation.
    pub organization: bool,
    /// How a link can be ended before it expires, for the user to read.
    pub cancel_hint: String,
}

/// A link to make. It only ever lets people read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkRequest {
    pub lifetime: Duration,
    /// Only people signed in to the same organisation, not anyone with it.
    pub organization: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareLink {
    pub url: String,
    /// When it really ends, which may differ from what was asked;
    /// `None` = never.
    pub expires_ms: Option<i64>,
}

/// One kept version of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileVersion {
    /// Means something only to the backend it came from.
    pub id: String,
    /// The file as it is now.
    pub current: bool,
    /// An Azure snapshot: taken on purpose rather than kept by the service.
    pub snapshot: bool,
    pub last_modified_ms: Option<i64>,
    pub size: Option<u64>,
    pub access_tier: Option<String>,
    pub modified_by: Option<String>,
}

/// Where to pick up a download: `offset` bytes of the content identified by
/// `etag` are already here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContinueFrom {
    pub offset: u64,
    pub etag: String,
}

/// A file's content on its way, from `start` on.
pub struct Download {
    pub body: ByteStream,
    /// Where `body` begins; 0 when a service ignored the request to continue.
    pub start: u64,
    /// Size of the whole file.
    pub size: Option<u64>,
    /// Changes whenever the content does.
    pub etag: Option<String>,
}

/// An unfinished upload, as the backend knows it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadSession {
    pub id: String,
    /// Anyone holding `id` can write the file: keep it as a secret.
    pub secret: bool,
}

impl std::fmt::Debug for UploadSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadSession").field("secret", &self.secret).finish_non_exhaustive()
    }
}

/// Where a backend finds the session to continue, and leaves the one it
/// started.
#[derive(Default)]
pub struct SessionSlot {
    session: Mutex<Option<UploadSession>>,
    on_change: Option<Box<dyn Fn(Option<UploadSession>) + Send + Sync>>,
}

impl SessionSlot {
    pub fn new(session: Option<UploadSession>, on_change: impl Fn(Option<UploadSession>) + Send + Sync + 'static) -> Self {
        Self { session: Mutex::new(session), on_change: Some(Box::new(on_change)) }
    }
    pub fn get(&self) -> Option<UploadSession> {
        self.session.lock().expect("session lock").clone()
    }
    pub fn set(&self, session: Option<UploadSession>) {
        *self.session.lock().expect("session lock") = session.clone();
        if let Some(f) = &self.on_change {
            f(session);
        }
    }
}

/// First byte and size of the whole file, from a `Content-Range: bytes 5-9/10` header.
pub(crate) fn content_range(value: &str) -> Option<(u64, u64)> {
    let (range, total) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    Some((range.split_once('-')?.0.trim().parse().ok()?, total.trim().parse().ok()?))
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

/// How soon a wait notices that it was cancelled.
pub(crate) const CANCEL_CHECK: Duration = Duration::from_millis(250);

/// Run `f`, but give up on it soon after `cancel` is set.
pub(crate) async fn unless_cancelled<T, E>(
    cancel: &CancelToken,
    f: impl Future<Output = std::result::Result<T, E>>,
) -> std::result::Result<T, TransferError>
where
    TransferError: From<E>,
{
    let cancelled = async {
        while !cancel.is_cancelled() {
            tokio::time::sleep(CANCEL_CHECK).await;
        }
    };
    tokio::select! {
        r = f => Ok(r?),
        () = cancelled => Err(TransferError::Cancelled),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_ranges() {
        assert_eq!(content_range("bytes 5-9/10"), Some((5, 10)));
        assert_eq!(content_range("bytes */10"), None);
        assert_eq!(content_range("bytes 0-4/*"), None);
    }

    #[test]
    fn sessions_are_not_printed() {
        let s = UploadSession { id: "https://secret".into(), secret: true };
        assert!(!format!("{s:?}").contains("https"));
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
