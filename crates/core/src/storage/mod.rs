//! The interface every storage backend implements, with the types and errors
//! that cross it. This module depends on nothing else in the crate: backends
//! implement it, use cases call it. Everything above this line (planning, bulk actions, the
//! transfer queue, the app) is written against [`Storage`] and never names a
//! provider.
//!
//! Vocabulary, kept from the first backend (Azure Blob):
//! - `container`: a top-level root of an account (an S3 bucket, a drive, a
//!   document library).
//! - names and prefixes: `/`-separated paths inside a container; a folder is
//!   a prefix ending in `/`.

use std::path::{Path, PathBuf};

use async_trait::async_trait;
use bytes::Bytes;
use futures::stream::BoxStream;

mod error;
mod types;

pub use error::{ErrorKind, StorageError, TransferError};
pub(crate) use error::is_busy;
pub(crate) use types::{check, content_range, unless_cancelled, CANCEL_CHECK};
pub use types::{
    changed, BlobEntry, BlobProperties, CancelToken, ContinueFrom, DeletePolicy, DetailRules, Details, DetailsChange, Download, Features,
    FileVersion, Headers, LinkRequest, LinkRules,
    ListPage, ProgressFn, PurgeOutcome, SessionSlot, ShareLink, UploadSession, MAX_TAGS,
};

pub type Result<T> = std::result::Result<T, StorageError>;

/// A file's content as it arrives.
pub type ByteStream = BoxStream<'static, Result<Bytes>>;

fn unsupported<T>(what: &str) -> Result<T> {
    Err(StorageError::other(format!("this kind of storage does not support {what}")))
}

/// One connected storage account.
///
/// Methods with a default body are optional abilities; the default says the
/// backend doesn't have them.
#[async_trait]
pub trait Storage: Send + Sync {
    // ---- containers ----

    /// Names of every container in the account.
    async fn list_roots(&self) -> Result<Vec<String>>;

    async fn create_root(&self, name: &str) -> Result<()>;

    async fn delete_root(&self, name: &str) -> Result<()>;

    // ---- listing ----

    /// One page of the folder `prefix` (empty = container root; otherwise
    /// ends with `/`): its sub-folders and files. `include_deleted` also
    /// returns soft-deleted files.
    async fn list_folder(
        &self,
        container: &str,
        prefix: &str,
        marker: Option<&str>,
        max_results: u32,
        include_deleted: bool,
    ) -> Result<ListPage>;

    /// One page of everything under `prefix`, recursively (no folders in the
    /// result, except directory entries flagged `is_directory` where folders
    /// are real). `max_results: None` asks for the backend's largest page.
    async fn list_flat_page(
        &self,
        container: &str,
        prefix: &str,
        include_deleted: bool,
        marker: Option<&str>,
        max_results: Option<u32>,
    ) -> Result<ListPage>;

    /// True if a live file (or real directory) has exactly this name.
    async fn exists(&self, container: &str, name: &str) -> Result<bool>;

    /// What the Properties dialog shows for one file.
    async fn properties(&self, container: &str, name: &str) -> Result<BlobProperties>;

    // ---- delete / restore ----

    /// Whether deletes are recoverable. Default: they are not.
    async fn delete_policy(&self) -> DeletePolicy {
        DeletePolicy {
            known: true,
            soft_delete_enabled: false,
            retention_days: None,
            allow_permanent_delete: false,
            recycle_bin: false,
        }
    }

    /// Delete one file (recoverably, where [`Storage::delete_policy`] says so).
    async fn delete(&self, container: &str, name: &str) -> Result<()>;

    /// Bring back a soft-deleted file.
    async fn undelete(&self, _container: &str, _name: &str) -> Result<()> {
        unsupported("restoring deleted files")
    }

    /// Permanently remove what is left of a soft-deleted file.
    async fn purge(&self, _container: &str, _name: &str) -> Result<PurgeOutcome> {
        unsupported("permanent delete")
    }

    // ---- copy ----

    /// Copy inside the account without the data passing through this machine;
    /// returns when the copy is complete. Overwrites `to`.
    async fn copy(&self, src_container: &str, from: &str, dest_container: &str, to: &str) -> Result<()>;

    // ---- share links, tiers, details, versions ----

    /// Which of the abilities below this account has.
    fn features(&self) -> Features {
        Features::default()
    }

    /// Make a link others can read `name` with. Callers check the request
    /// against [`Storage::features`] first (`ops::share_link` does).
    async fn share_link(&self, _container: &str, _name: &str, _request: &LinkRequest) -> Result<ShareLink> {
        unsupported("share links")
    }

    /// Move a file to another access tier. Leaving an archive tier only
    /// starts here; the service finishes it hours later.
    async fn set_tier(&self, _container: &str, _name: &str, _tier: &str) -> Result<()> {
        unsupported("access tiers")
    }

    /// What of a file can be edited.
    async fn details(&self, _container: &str, _name: &str) -> Result<Details> {
        unsupported("editing details")
    }

    /// Change what `change` mentions and nothing else. Fails with
    /// [`ErrorKind::Changed`] if the file is changed at the same time.
    /// Callers check `change` first (`ops::set_details` does).
    async fn set_details(&self, _container: &str, _name: &str, _change: &DetailsChange) -> Result<()> {
        unsupported("editing details")
    }

    /// The versions kept of a file, newest first, the current one included.
    async fn list_versions(&self, _container: &str, _name: &str) -> Result<Vec<FileVersion>> {
        unsupported("earlier versions")
    }

    /// Make an earlier version the current one. What is current now is kept
    /// as a version, or this fails: restoring never loses anything.
    async fn restore_version(&self, _container: &str, _name: &str, _version: &str) -> Result<()> {
        unsupported("earlier versions")
    }

    /// Start downloading an earlier version.
    async fn download_version(&self, _container: &str, _name: &str, _version: &str) -> Result<ByteStream> {
        unsupported("earlier versions")
    }

    // ---- this computer ----

    /// Where a file or folder is on this computer; `None` for storage
    /// elsewhere. Transfers read and write that path directly.
    fn local_path(&self, _container: &str, _name: &str) -> Result<Option<PathBuf>> {
        Ok(None)
    }

    // ---- names ----

    /// True when names differing only in upper and lower case are the same file.
    fn ignores_case(&self) -> bool {
        false
    }

    // ---- folders ----

    /// True when folders in `container` are real directories that can be
    /// renamed and deleted as a unit (the three methods below). False when a
    /// folder is only a shared name prefix, kept visible by a placeholder file.
    async fn has_real_folders(&self, _container: &str) -> Result<bool> {
        Ok(false)
    }

    /// Rename or move a file or directory in one step. With
    /// `overwrite == false` it fails if `to` exists.
    async fn rename_path(&self, _container: &str, _from: &str, _to: &str, _overwrite: bool) -> Result<()> {
        unsupported("renaming in place")
    }

    /// Create a directory; [`ErrorKind::AlreadyExists`] if the name is taken.
    async fn create_directory(&self, _container: &str, _path: &str) -> Result<()> {
        unsupported("real folders")
    }

    /// Delete a directory and everything in it.
    async fn delete_directory(&self, _container: &str, _path: &str) -> Result<()> {
        unsupported("real folders")
    }

    /// Create a zero-byte file (the placeholder that keeps a prefix-only
    /// folder visible).
    async fn create_empty_file(&self, container: &str, name: &str) -> Result<()>;

    // ---- content ----

    /// Upload a local file to `container/name` (overwrites), reporting
    /// progress and stopping when cancelled. Returns the file's size.
    ///
    /// Continues the upload in `session` if there is one the service still
    /// knows, reporting what is already there as progress. A backend that
    /// sends a file in pieces leaves its session in `session`, also when it
    /// fails: the caller continues it or calls [`Storage::discard_upload`].
    /// The caller makes sure the local file is still the same.
    async fn upload(
        &self,
        container: &str,
        name: &str,
        path: &Path,
        session: &SessionSlot,
        progress: ProgressFn,
        cancel: &CancelToken,
    ) -> std::result::Result<u64, TransferError>;

    /// Drop what an unfinished upload left at the service, where that is
    /// possible. Best effort.
    async fn discard_upload(&self, _container: &str, _name: &str, _session: &UploadSession) {}

    /// Upload in one go: a failure leaves nothing to continue.
    async fn upload_file(
        &self,
        container: &str,
        name: &str,
        path: &Path,
        progress: ProgressFn,
        cancel: &CancelToken,
    ) -> std::result::Result<u64, TransferError> {
        let slot = SessionSlot::default();
        let result = self.upload(container, name, path, &slot, progress, cancel).await;
        if let (Err(_), Some(session)) = (&result, slot.get()) {
            self.discard_upload(container, name, &session).await;
        }
        result
    }

    /// Start downloading `container/name`, or continue. When the content is
    /// not the one `from` names this may fail with [`ErrorKind::Changed`], or
    /// return a different `etag`: callers check.
    async fn download_from(&self, container: &str, name: &str, from: Option<&ContinueFrom>) -> Result<Download>;

    /// Start downloading `container/name`.
    async fn download_stream(&self, container: &str, name: &str) -> Result<ByteStream> {
        Ok(self.download_from(container, name, None).await?.body)
    }
}
