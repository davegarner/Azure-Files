//! Blob management: delete (respecting the account's soft-delete policy),
//! restore (undelete) and permanent delete ("purge").
//!
//! Azure facts this module is built around (Delete Blob REST docs):
//! - Soft-delete is an account setting; a normal delete is soft when enabled.
//! - `deletetype=permanent` only works on soft-deleted *snapshots or versions*,
//!   and only when the account allows permanent delete. A soft-deleted base
//!   blob cannot be purged before its retention period ends.

use azure_core::{
    error::{CheckSuccessOptions, ErrorKind},
    http::{Context, Method, PipelineSendOptions, Request},
};
use azure_storage_blob::models::{BlobClientDeleteOptions, DeleteSnapshotsOptionType};
use futures::StreamExt;
use serde::Serialize;

use crate::{
    client::{AccountClient, SERVICE_VERSION},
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
        let mut request = Request::new(url, Method::Delete);
        request.insert_header("x-ms-version", SERVICE_VERSION);
        client
            .pipeline()
            .send(
                &Context::new(),
                &mut request,
                Some(PipelineSendOptions { check_success: CheckSuccessOptions { success_codes: &[202] }, ..Default::default() }),
            )
            .await?;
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
        names.extend(entries.into_iter().filter(|e| e.deleted == deleted).map(|e| e.name));
    }
    names.sort();
    names.dedup();
    Ok(names)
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
            Err(e) => {
                let auth = *e.kind() == ErrorKind::Credential;
                out.failed.push(BulkFailure { name, error: e.to_string(), auth });
            }
        }
    }
    out.not_purgeable.sort();
    out.failed.sort_by(|a, b| a.name.cmp(&b.name));
    out
}
