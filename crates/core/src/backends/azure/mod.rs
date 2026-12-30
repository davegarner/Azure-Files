//! Azure Blob Storage backend: [`AccountClient`] implements [`Storage`].
//!
//! Code in this module speaks `azure_core` types; they are converted to the
//! neutral ones here, at the trait boundary, and nowhere else.

pub mod blob;
pub mod client;
pub mod dfs;
mod details;
mod http;
pub mod listing;
pub mod sas;
mod versions;

use std::num::NonZero;
use std::path::Path;

use async_trait::async_trait;
use azure_core::http::StatusCode;
use azure_storage_blob::models::{AccessTier, BlobClientDownloadOptions};
use futures::{StreamExt, TryStreamExt};

use crate::speed::DOWNLOADS;
use crate::storage::{
    content_range, is_busy, BlobProperties, ByteStream, CancelToken, ContinueFrom, DeletePolicy, DetailRules, Details, DetailsChange, Download, ErrorKind, Features,
    FileVersion, LinkRequest, LinkRules, ListPage, ProgressFn, PurgeOutcome, Result, SessionSlot, ShareLink, Storage, StorageError,
    TransferError,
};
use client::AccountClient;
use sas::LinkSigner;

/// Tiers a block blob can be moved between, dearest storage first.
const TIERS: [&str; 4] = ["Hot", "Cool", "Cold", "Archive"];

/// Keeps the message Azure gave; a credential failure becomes
/// [`ErrorKind::Auth`] and a 404 [`ErrorKind::NotFound`].
impl From<azure_core::Error> for StorageError {
    fn from(e: azure_core::Error) -> Self {
        let kind = if *e.kind() == azure_core::error::ErrorKind::Credential {
            ErrorKind::Auth
        } else if e.http_status() == Some(StatusCode::NotFound) {
            ErrorKind::NotFound
        } else if e.http_status() == Some(StatusCode::PreconditionFailed) {
            ErrorKind::Changed
        } else if matches!(e.kind(), azure_core::error::ErrorKind::Io | azure_core::error::ErrorKind::Connection)
            || e.http_status().is_some_and(|s| is_busy(s.into()))
        {
            ErrorKind::Interrupted
        } else {
            ErrorKind::Other
        };
        StorageError::new(kind, e.to_string()).with_source(e)
    }
}

impl From<azure_core::Error> for TransferError {
    fn from(e: azure_core::Error) -> Self {
        TransferError::Storage(e.into())
    }
}

#[async_trait]
impl Storage for AccountClient {
    async fn list_roots(&self) -> Result<Vec<String>> {
        Ok(client::list_container_names(self).await?)
    }

    async fn create_root(&self, name: &str) -> Result<()> {
        Ok(blob::create_container(self, name).await?)
    }

    async fn delete_root(&self, name: &str) -> Result<()> {
        Ok(blob::delete_container(self, name).await?)
    }

    async fn list_folder(
        &self,
        container: &str,
        prefix: &str,
        marker: Option<&str>,
        max_results: u32,
        include_deleted: bool,
    ) -> Result<ListPage> {
        Ok(listing::list_folder(self, container, prefix, marker, max_results, include_deleted).await?)
    }

    async fn list_flat_page(
        &self,
        container: &str,
        prefix: &str,
        include_deleted: bool,
        marker: Option<&str>,
        max_results: Option<u32>,
    ) -> Result<ListPage> {
        Ok(listing::flat_page(self, container, prefix, include_deleted, marker, max_results).await?)
    }

    async fn exists(&self, container: &str, name: &str) -> Result<bool> {
        Ok(blob::blob_exists(self, container, name).await?)
    }

    async fn properties(&self, container: &str, name: &str) -> Result<BlobProperties> {
        Ok(blob::blob_properties(self, container, name).await?)
    }

    async fn delete_policy(&self) -> DeletePolicy {
        blob::delete_policy(self).await
    }

    async fn delete(&self, container: &str, name: &str) -> Result<()> {
        Ok(blob::delete_blob(self, container, name).await?)
    }

    async fn undelete(&self, container: &str, name: &str) -> Result<()> {
        Ok(blob::undelete_blob(self, container, name).await?)
    }

    async fn purge(&self, container: &str, name: &str) -> Result<PurgeOutcome> {
        Ok(blob::purge_blob(self, container, name).await?)
    }

    async fn copy(&self, src_container: &str, from: &str, dest_container: &str, to: &str) -> Result<()> {
        Ok(blob::copy_blob_between(self, src_container, from, dest_container, to).await?)
    }

    fn features(&self) -> Features {
        let links = |max_days: Option<u32>, cancel_hint: &str| LinkRules {
            max_days,
            folders: false,
            organization: false,
            cancel_hint: cancel_hint.into(),
        };
        let (share_links, no_links_reason) = match &self.signer {
            LinkSigner::AccountKey(_) => (
                Some(links(None, "To end it sooner, move or delete the file, or renew the storage account's key, which also disconnects everything else using that key.")),
                None,
            ),
            LinkSigner::Delegation { .. } => (
                Some(links(Some(sas::DELEGATION_MAX_DAYS), "To end it sooner, move or delete the file, or have an administrator revoke the storage account's delegation keys.")),
                None,
            ),
            LinkSigner::None => (None, Some("Accounts added with a shared access signature can't make links".into())),
        };
        Features { share_links, no_links_reason, tiers: TIERS.map(String::from).to_vec(), versions: true, details: Some(DetailRules { metadata_words: true, hint: "Azure keeps metadata names in lower case once they are edited here." }) }
    }

    async fn share_link(&self, container: &str, name: &str, request: &LinkRequest) -> Result<ShareLink> {
        let lifetime = i64::try_from(request.lifetime.as_millis()).map_err(|_| StorageError::other("that is too long"))?;
        let (url, expires) = sas::read_link(self, container, name, lifetime).await?;
        Ok(ShareLink { url: url.into(), expires_ms: Some(expires) })
    }

    async fn set_tier(&self, container: &str, name: &str, tier: &str) -> Result<()> {
        // Never fails: an unknown name is passed on for the service to refuse.
        let tier: AccessTier = tier.parse().unwrap_or_else(|_| AccessTier::UnknownValue(tier.to_string()));
        self.service.blob_container_client(container).blob_client(name).set_tier(tier, None).await.map_err(StorageError::from)?;
        Ok(())
    }

    async fn details(&self, container: &str, name: &str) -> Result<Details> {
        details::read(self, container, name).await
    }

    async fn set_details(&self, container: &str, name: &str, change: &DetailsChange) -> Result<()> {
        details::change(self, container, name, change).await
    }

    async fn list_versions(&self, container: &str, name: &str) -> Result<Vec<FileVersion>> {
        Ok(versions::list(self, container, name).await?)
    }

    async fn restore_version(&self, container: &str, name: &str, version: &str) -> Result<()> {
        Ok(versions::restore(self, container, name, version).await?)
    }

    async fn download_version(&self, container: &str, name: &str, version: &str) -> Result<ByteStream> {
        let body = versions::client(self, container, name, version)?.download(None).await.map_err(StorageError::from)?.body;
        Ok(body.map_err(StorageError::from).boxed())
    }

    /// Real folders = hierarchical namespace (Data Lake Gen2).
    async fn has_real_folders(&self, container: &str) -> Result<bool> {
        Ok(self.is_hns(container).await?)
    }

    async fn rename_path(&self, container: &str, from: &str, to: &str, overwrite: bool) -> Result<()> {
        Ok(dfs::rename(self, container, from, to, overwrite).await?)
    }

    async fn create_directory(&self, container: &str, path: &str) -> Result<()> {
        dfs::create_directory(self, container, path).await.map_err(|e| {
            let taken = matches!(e.http_status(), Some(StatusCode::Conflict | StatusCode::PreconditionFailed));
            let e = StorageError::from(e);
            if taken { e.with_kind(ErrorKind::AlreadyExists) } else { e }
        })
    }

    async fn delete_directory(&self, container: &str, path: &str) -> Result<()> {
        Ok(dfs::delete_path(self, container, path, true).await?)
    }

    async fn create_empty_file(&self, container: &str, name: &str) -> Result<()> {
        Ok(blob::put_empty(self, container, name).await?)
    }

    async fn upload(
        &self,
        container: &str,
        name: &str,
        path: &Path,
        session: &SessionSlot,
        progress: ProgressFn,
        cancel: &CancelToken,
    ) -> std::result::Result<u64, TransferError> {
        blob::upload(self, container, name, path, session, progress, cancel).await
    }

    // No `discard_upload`: Azure can't drop blocks, and does so itself after a week.

    async fn download_from(&self, container: &str, name: &str, from: Option<&ContinueFrom>) -> Result<Download> {
        let blob = self.service.blob_container_client(container).blob_client(name);
        // The SDK fetches several large pieces ahead. Under a speed limit that
        // would be bursts at full speed, with long pauses between them.
        let piece = DOWNLOADS.get().map(|rate| (rate as usize).clamp(MIN_PIECE, MAX_PIECE));
        let options = BlobClientDownloadOptions {
            range: from.map(|f| (f.offset..).into()),
            if_match: from.map(|f| f.etag.clone().into()),
            partition_size: piece.and_then(NonZero::new),
            parallel: piece.filter(|p| *p < MAX_PIECE).and(NonZero::new(1)),
            ..Default::default()
        };
        let out = blob.download(Some(options)).await?;
        // The SDK asks for a range even when the whole blob is wanted.
        let range = out.headers.get_optional_str(&"content-range".into()).and_then(content_range);
        Ok(Download {
            start: range.map_or(0, |(start, _)| start),
            size: range.map(|(_, total)| total).or(out.properties.content_length),
            etag: out.properties.etag.map(|e| e.to_string()),
            body: out.body.map_err(StorageError::from).boxed(),
        })
    }
}

/// Sizes of the pieces a download is fetched in under a speed limit.
const MIN_PIECE: usize = 256 * 1024;
const MAX_PIECE: usize = 4 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_keep_their_message_and_meaning() {
        let e = azure_core::Error::with_message(azure_core::error::ErrorKind::Credential, "session expired");
        let text = e.to_string();
        let s = StorageError::from(e);
        assert!(s.is_auth());
        assert_eq!(s.to_string(), text);

        let e = azure_core::Error::with_message(azure_core::error::ErrorKind::Other, "boom");
        assert_eq!(StorageError::from(e).kind(), ErrorKind::Other);
    }
}
