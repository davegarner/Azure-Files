//! Earlier versions of a blob. Azure has two kinds: *versions*, kept by the
//! service at every change when blob versioning is on, and *snapshots*, taken
//! by someone on purpose. Both are listed and restored the same way.

use azure_core::error::ErrorKind;
use azure_storage_blob::{models::BlobClientGetPropertiesResultHeaders, BlobClient};

use super::{
    blob::copy_from,
    client::AccountClient,
    listing::{list_snapshots_and_versions, RawBlob},
};
use crate::storage::FileVersion;

// How the two kinds are told apart in `FileVersion::id`.
const VERSION: &str = "version:";
const SNAPSHOT: &str = "snapshot:";

/// Newest first, the current one on top.
fn to_versions(blobs: Vec<RawBlob>) -> Vec<FileVersion> {
    // Both kinds are named by the time they were made, in one format.
    let mut found: Vec<(String, FileVersion)> = blobs
        .into_iter()
        .map(|b| {
            let snapshot = b.snapshot.is_some();
            let current = !snapshot && (b.is_current_version || b.version_id.is_none());
            let (kind, time) = match (b.snapshot, b.version_id) {
                (Some(s), _) => (SNAPSHOT, s),
                (None, v) => (VERSION, v.unwrap_or_default()),
            };
            let version = FileVersion {
                id: format!("{kind}{time}"),
                current,
                snapshot,
                last_modified_ms: b.entry.last_modified_ms,
                size: Some(b.entry.size),
                access_tier: b.entry.access_tier,
                modified_by: None,
            };
            (time, version)
        })
        .collect();
    found.sort_by(|(at, a), (bt, b)| b.current.cmp(&a.current).then_with(|| bt.cmp(at)));
    found.into_iter().map(|(_, v)| v).collect()
}

pub async fn list(client: &AccountClient, container: &str, name: &str) -> azure_core::Result<Vec<FileVersion>> {
    // Hierarchical accounts have snapshots but no versioning.
    let include = if client.is_hns(container).await.unwrap_or(false) { "snapshots" } else { "snapshots,versions" };
    Ok(to_versions(list_snapshots_and_versions(client, container, name, include).await?))
}

/// The blob as it was in `version` (an id from [`list`]).
pub fn client(client: &AccountClient, container: &str, name: &str, version: &str) -> azure_core::Result<BlobClient> {
    let blob = client.service.blob_container_client(container).blob_client(name);
    if let Some(time) = version.strip_prefix(SNAPSHOT).filter(|t| !t.is_empty()) {
        return blob.with_snapshot(time);
    }
    if let Some(time) = version.strip_prefix(VERSION).filter(|t| !t.is_empty()) {
        return blob.with_version(time);
    }
    Err(azure_core::Error::with_message(ErrorKind::Other, "that is not an earlier version"))
}

pub async fn restore(account: &AccountClient, container: &str, name: &str, version: &str) -> azure_core::Result<()> {
    let source = client(account, container, name, version)?.url().to_string();
    let current = account.service.blob_container_client(container).blob_client(name);
    // Without a version of its own, the content being replaced would be gone.
    if current.get_properties(None).await?.version_id()?.is_none() {
        current.create_snapshot(None).await?;
    }
    copy_from(account, source, name, container, name).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::BlobEntry;

    fn blob(snapshot: Option<&str>, version: Option<&str>, current: bool) -> RawBlob {
        RawBlob {
            entry: BlobEntry {
                name: "a".into(),
                size: 1,
                last_modified_ms: None,
                content_type: None,
                access_tier: None,
                deleted: false,
                remaining_retention_days: None,
                is_directory: false,
            },
            snapshot: snapshot.map(Into::into),
            version_id: version.map(Into::into),
            is_current_version: current,
        }
    }

    fn ids(blobs: Vec<RawBlob>) -> Vec<(String, bool)> {
        to_versions(blobs).into_iter().map(|v| (v.id, v.current)).collect()
    }

    #[test]
    fn newest_first_with_the_current_one_on_top() {
        let t = |n: u32| format!("2024-01-0{n}T00:00:00.0000000Z");
        assert_eq!(
            ids(vec![blob(None, Some(&t(1)), false), blob(Some(&t(2)), None, false), blob(None, Some(&t(3)), true)]),
            [(format!("version:{}", t(3)), true), (format!("snapshot:{}", t(2)), false), (format!("version:{}", t(1)), false)]
        );
        // Versioning since turned off: the live blob has no version of its own.
        assert_eq!(
            ids(vec![blob(None, Some(&t(4)), false), blob(None, None, false)]),
            [("version:".to_string(), true), (format!("version:{}", t(4)), false)]
        );
    }
}
