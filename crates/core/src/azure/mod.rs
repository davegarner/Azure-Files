//! Azure Blob Storage backend: [`AccountClient`] implements [`Storage`].
//!
//! Code in this module speaks `azure_core` types; they are converted to the
//! neutral ones here, at the trait boundary, and nowhere else.

pub mod blob;
pub mod client;
pub mod dfs;
pub mod listing;

use std::path::Path;

use async_trait::async_trait;
use azure_core::http::StatusCode;
use futures::{StreamExt, TryStreamExt};

use crate::{
    listing::ListPage,
    ops::{BlobProperties, DeletePolicy, PurgeOutcome},
    storage::{ByteStream, ErrorKind, Result, Storage, StorageError},
    transfers::{CancelToken, ProgressFn, TransferError},
};
use client::AccountClient;

/// Keeps the message Azure gave; a credential failure becomes
/// [`ErrorKind::Auth`] and a 404 [`ErrorKind::NotFound`].
impl From<azure_core::Error> for StorageError {
    fn from(e: azure_core::Error) -> Self {
        let kind = if *e.kind() == azure_core::error::ErrorKind::Credential {
            ErrorKind::Auth
        } else if e.http_status() == Some(StatusCode::NotFound) {
            ErrorKind::NotFound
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

    async fn upload_file(
        &self,
        container: &str,
        name: &str,
        path: &Path,
        progress: ProgressFn,
        cancel: &CancelToken,
    ) -> std::result::Result<u64, TransferError> {
        blob::upload_file(self, container, name, path, progress, cancel).await
    }

    async fn download_stream(&self, container: &str, name: &str) -> Result<ByteStream> {
        let blob = self.service.blob_container_client(container).blob_client(name);
        let body = blob.download(None).await?.body;
        Ok(body.map_err(StorageError::from).boxed())
    }
}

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
