//! Hierarchical blob listing ("folders") via the List Blobs REST API with
//! `delimiter=/`. Spec:
//! <https://learn.microsoft.com/rest/api/storageservices/list-blobs>

use azure_core::{
    error::ErrorKind,
    http::{Method, Request},
};
use std::collections::HashSet;

use futures::StreamExt;
use serde::{Deserialize, Serialize};

use crate::client::AccountClient;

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

// ---- XML shape ----

#[derive(Deserialize)]
struct EnumerationResults {
    #[serde(rename = "Blobs", default)]
    blobs: BlobsXml,
    #[serde(rename = "NextMarker", default)]
    next_marker: Option<String>,
}

#[derive(Deserialize, Default)]
struct BlobsXml {
    #[serde(rename = "$value", default)]
    items: Vec<ItemXml>,
}

#[derive(Deserialize)]
enum ItemXml {
    Blob(BlobXml),
    BlobPrefix(PrefixXml),
}

#[derive(Deserialize)]
struct NameXml {
    #[serde(rename = "@Encoded", default)]
    encoded: Option<bool>,
    #[serde(rename = "$text", default)]
    value: String,
}

impl NameXml {
    /// Names with characters invalid in XML are percent-encoded and flagged.
    fn decoded(self) -> String {
        if self.encoded == Some(true) {
            url::form_urlencoded::parse(format!("x={}", self.value.replace('+', "%2B")).as_bytes())
                .next()
                .map(|(_, v)| v.into_owned())
                .unwrap_or(self.value)
        } else {
            self.value
        }
    }
}

#[derive(Deserialize)]
struct BlobXml {
    #[serde(rename = "Name")]
    name: NameXml,
    #[serde(rename = "Deleted", default)]
    deleted: Option<bool>,
    #[serde(rename = "Snapshot", default)]
    snapshot: Option<String>,
    #[serde(rename = "VersionId", default)]
    version_id: Option<String>,
    #[serde(rename = "Properties")]
    properties: PropertiesXml,
    #[serde(rename = "Metadata", default)]
    metadata: Option<MetadataXml>,
}

#[derive(Deserialize, Default)]
struct MetadataXml {
    #[serde(rename = "hdi_isfolder", default)]
    hdi_isfolder: Option<String>,
}

#[derive(Deserialize)]
struct PropertiesXml {
    #[serde(rename = "Content-Length", default)]
    content_length: Option<u64>,
    #[serde(rename = "Last-Modified", default)]
    last_modified: Option<String>,
    #[serde(rename = "Content-Type", default)]
    content_type: Option<String>,
    #[serde(rename = "AccessTier", default)]
    access_tier: Option<String>,
    #[serde(rename = "RemainingRetentionDays", default)]
    remaining_retention_days: Option<u32>,
}

#[derive(Deserialize)]
struct PrefixXml {
    #[serde(rename = "Name")]
    name: NameXml,
}

fn http_date_to_ms(s: &str) -> Option<i64> {
    let t = httpdate::parse_http_date(s).ok()?;
    let d = t.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(d.as_millis()).ok()
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|v| !v.is_empty())
}

/// A listed blob plus the identifiers of a snapshot or version, if it is one.
pub(crate) struct RawBlob {
    pub entry: BlobEntry,
    pub snapshot: Option<String>,
    pub version_id: Option<String>,
}

pub(crate) struct RawPage {
    pub folders: Vec<String>,
    pub blobs: Vec<RawBlob>,
    pub next_marker: Option<String>,
}

fn parse_raw(xml: &str) -> Result<RawPage, quick_xml::DeError> {
    // Strip a UTF-8 BOM if present.
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    let r: EnumerationResults = quick_xml::de::from_str(xml)?;
    let mut page = RawPage { folders: Vec::new(), blobs: Vec::new(), next_marker: non_empty(r.next_marker) };
    for item in r.blobs.items {
        match item {
            ItemXml::BlobPrefix(p) => page.folders.push(p.name.decoded()),
            ItemXml::Blob(b) => {
                let deleted = b.deleted.unwrap_or(false);
                page.blobs.push(RawBlob {
                    entry: BlobEntry {
                        name: b.name.decoded(),
                        size: b.properties.content_length.unwrap_or(0),
                        last_modified_ms: b.properties.last_modified.as_deref().and_then(http_date_to_ms),
                        content_type: non_empty(b.properties.content_type),
                        access_tier: non_empty(b.properties.access_tier),
                        deleted,
                        remaining_retention_days: if deleted { b.properties.remaining_retention_days } else { None },
                        is_directory: b
                            .metadata
                            .and_then(|m| m.hdi_isfolder)
                            .is_some_and(|v| v.eq_ignore_ascii_case("true")),
                    },
                    snapshot: non_empty(b.snapshot),
                    version_id: non_empty(b.version_id),
                })
            }
        }
    }
    Ok(page)
}

/// Parse a List Blobs response body.
pub fn parse_list_blobs_xml(xml: &str) -> Result<ListPage, quick_xml::DeError> {
    let raw = parse_raw(xml)?;
    Ok(ListPage {
        folders: raw.folders,
        blobs: raw.blobs.into_iter().map(|b| b.entry).collect(),
        next_marker: raw.next_marker,
    })
}

/// List one page of the "folder" `prefix` (empty = container root; otherwise
/// should end with `/`). `include_deleted` also returns soft-deleted blobs.
pub async fn list_folder(
    client: &AccountClient,
    container: &str,
    prefix: &str,
    marker: Option<&str>,
    max_results: u32,
    include_deleted: bool,
) -> azure_core::Result<ListPage> {
    let mut url = client.container_url(container);
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("restype", "container").append_pair("comp", "list").append_pair("delimiter", "/");
        q.append_pair("maxresults", &max_results.to_string());
        if include_deleted {
            // Metadata identifies deleted HNS directories (hdi_isfolder).
            q.append_pair("include", "deleted,metadata");
        }
        if !prefix.is_empty() {
            q.append_pair("prefix", prefix);
        }
        if let Some(m) = marker.filter(|m| !m.is_empty()) {
            q.append_pair("marker", m);
        }
    }
    let text = send_list(client, url).await?;
    parse_list_blobs_xml(&text)
        .map_err(parse_error)
}

/// Every blob under `prefix` (recursive). With `include_deleted`, soft-deleted
/// blobs are included and flagged. On hierarchical-namespace accounts the
/// result includes directory entries, flagged `is_directory`.
pub async fn list_flat(
    client: &AccountClient,
    container: &str,
    prefix: &str,
    include_deleted: bool,
) -> azure_core::Result<Vec<BlobEntry>> {
    let mut out = Vec::new();
    let mut marker: Option<String> = None;
    loop {
        let page = flat_page(client, container, prefix, include_deleted, marker.as_deref(), None).await?;
        out.extend(page.blobs);
        match page.next_marker {
            Some(m) => marker = Some(m),
            None => return Ok(out),
        }
    }
}

/// One page (up to 5000 blobs) of a recursive listing under `prefix`, with metadata.
async fn flat_page(
    client: &AccountClient,
    container: &str,
    prefix: &str,
    include_deleted: bool,
    marker: Option<&str>,
    max_results: Option<u32>,
) -> azure_core::Result<ListPage> {
    let mut url = client.container_url(container);
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("restype", "container").append_pair("comp", "list");
        q.append_pair("include", if include_deleted { "deleted,metadata" } else { "metadata" });
        if let Some(n) = max_results {
            q.append_pair("maxresults", &n.to_string());
        }
        if !prefix.is_empty() {
            q.append_pair("prefix", prefix);
        }
        if let Some(m) = marker {
            q.append_pair("marker", m);
        }
    }
    let text = send_list(client, url).await?;
    parse_list_blobs_xml(&text)
        .map_err(parse_error)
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
pub async fn existing_names(client: &AccountClient, container: &str, names: &[String]) -> azure_core::Result<HashSet<String>> {
    let budget = (names.len() / NAMES_PER_LISTED_PAGE).max(1) as u32;
    existing_names_with(client, container, names, budget, None).await
}

/// [`existing_names`] with an explicit page budget and page size (tests).
#[doc(hidden)]
pub async fn existing_names_with(
    client: &AccountClient,
    container: &str,
    names: &[String],
    max_pages: u32,
    page_size: Option<u32>,
) -> azure_core::Result<HashSet<String>> {
    let wanted: HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut found: HashSet<String> = HashSet::new();
    if wanted.len() >= HEAD_ONLY_BELOW {
        let prefix = common_folder(names);
        let mut marker: Option<String> = None;
        for _ in 0..max_pages {
            let Ok(page) = flat_page(client, container, prefix, false, marker.as_deref(), page_size).await else {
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
    let checks: Vec<azure_core::Result<Option<String>>> = futures::stream::iter(unresolved)
        .map(|n| async move {
            let exists = client.service.blob_container_client(container).blob_client(&n).exists().await?;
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
        if b.is_directory || b.deleted {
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
    client: &AccountClient,
    container: &str,
    prefix: &str,
    max_pages: u32,
) -> azure_core::Result<FolderStats> {
    let mut stats = FolderStats::default();
    let mut marker: Option<String> = None;
    for _ in 0..max_pages {
        let page = flat_page(client, container, prefix, false, marker.as_deref(), None).await?;
        page.blobs.iter().for_each(|b| stats.add(b));
        match page.next_marker {
            Some(m) => marker = Some(m),
            None => return Ok(stats),
        }
    }
    stats.truncated = true;
    Ok(stats)
}

/// Every snapshot and version (deleted or not) of exactly `blob_name`.
pub(crate) async fn list_snapshots_and_versions(
    client: &AccountClient,
    container: &str,
    blob_name: &str,
) -> azure_core::Result<Vec<RawBlob>> {
    let mut out = Vec::new();
    let mut marker: Option<String> = None;
    loop {
        let mut url = client.container_url(container);
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("restype", "container").append_pair("comp", "list");
            q.append_pair("include", "deleted,snapshots,versions");
            q.append_pair("prefix", blob_name);
            if let Some(m) = &marker {
                q.append_pair("marker", m);
            }
        }
        let text = send_list(client, url).await?;
        let page = parse_raw(&text)
            .map_err(parse_error)?;
        out.extend(page.blobs.into_iter().filter(|b| b.entry.name == blob_name));
        match page.next_marker {
            Some(m) => marker = Some(m),
            None => return Ok(out),
        }
    }
}

fn parse_error(e: impl std::fmt::Display) -> azure_core::Error {
    azure_core::Error::with_message(ErrorKind::DataConversion, format!("could not parse list response: {e}"))
}

async fn send_list(client: &AccountClient, url: url::Url) -> azure_core::Result<String> {
    let mut request = Request::new(url, Method::Get);
    let body = client.send_raw(&mut request, &[200]).await?.into_body();
    std::str::from_utf8(body.as_ref())
        .map(str::to_owned)
        .map_err(|e| azure_core::Error::with_message(ErrorKind::DataConversion, format!("list response not UTF-8: {e}")))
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

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<EnumerationResults ServiceEndpoint="https://a.blob.core.windows.net/" ContainerName="c">
  <Prefix>photos/</Prefix>
  <MaxResults>2</MaxResults>
  <Delimiter>/</Delimiter>
  <Blobs>
    <BlobPrefix><Name>photos/2023/</Name></BlobPrefix>
    <Blob>
      <Name>photos/a b.jpg</Name>
      <Properties>
        <Creation-Time>Mon, 01 Jan 2024 00:00:00 GMT</Creation-Time>
        <Last-Modified>Tue, 02 Jan 2024 03:04:05 GMT</Last-Modified>
        <Etag>0x1</Etag>
        <Content-Length>1234</Content-Length>
        <Content-Type>image/jpeg</Content-Type>
        <Content-MD5 />
        <BlobType>BlockBlob</BlobType>
        <AccessTier>Hot</AccessTier>
      </Properties>
      <OrMetadata />
    </Blob>
    <BlobPrefix><Name>photos/2024/</Name></BlobPrefix>
    <Blob>
      <Name Encoded="true">photos/%EF%BF%BEodd.txt</Name>
      <Properties><Content-Length>0</Content-Length><Content-Type /></Properties>
    </Blob>
  </Blobs>
  <NextMarker>2!abc</NextMarker>
</EnumerationResults>"#;

    #[test]
    fn parses_folders_blobs_and_marker() {
        let p = parse_list_blobs_xml(SAMPLE).unwrap();
        assert_eq!(p.folders, vec!["photos/2023/", "photos/2024/"]);
        assert_eq!(p.blobs.len(), 2);
        assert_eq!(
            p.blobs[0],
            BlobEntry {
                name: "photos/a b.jpg".into(),
                size: 1234,
                last_modified_ms: Some(1_704_164_645_000),
                content_type: Some("image/jpeg".into()),
                access_tier: Some("Hot".into()),
                deleted: false,
                remaining_retention_days: None,
                is_directory: false,
            }
        );
        assert_eq!(p.blobs[1].name, "photos/\u{fffe}odd.txt");
        assert_eq!(p.blobs[1].size, 0);
        assert_eq!(p.blobs[1].content_type, None);
        assert_eq!(p.next_marker.as_deref(), Some("2!abc"));
    }

    #[test]
    fn parses_deleted_snapshots_and_versions() {
        let xml = r#"<EnumerationResults><Blobs>
  <Blob><Name>a.txt</Name><Deleted>true</Deleted>
    <Properties><Content-Length>5</Content-Length><DeletedTime>Tue, 02 Jan 2024 03:04:05 GMT</DeletedTime><RemainingRetentionDays>6</RemainingRetentionDays></Properties></Blob>
  <Blob><Name>a.txt</Name><Snapshot>2024-01-01T00:00:00.0000000Z</Snapshot><Deleted>true</Deleted>
    <Properties><Content-Length>5</Content-Length></Properties></Blob>
  <Blob><Name>a.txt</Name><VersionId>2024-01-02T00:00:00.0000000Z</VersionId>
    <Properties><Content-Length>5</Content-Length></Properties></Blob>
</Blobs></EnumerationResults>"#;
        let raw = parse_raw(xml).unwrap();
        assert_eq!(raw.blobs.len(), 3);
        assert!(raw.blobs[0].entry.deleted);
        assert_eq!(raw.blobs[0].entry.remaining_retention_days, Some(6));
        assert_eq!(raw.blobs[0].snapshot, None);
        assert_eq!(raw.blobs[1].snapshot.as_deref(), Some("2024-01-01T00:00:00.0000000Z"));
        assert!(!raw.blobs[2].entry.deleted);
        assert_eq!(raw.blobs[2].entry.remaining_retention_days, None);
        assert_eq!(raw.blobs[2].version_id.as_deref(), Some("2024-01-02T00:00:00.0000000Z"));
    }

    #[test]
    fn empty_container_and_empty_marker() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?><EnumerationResults ContainerName="c"><Blobs /><NextMarker /></EnumerationResults>"#;
        assert_eq!(parse_list_blobs_xml(xml).unwrap(), ListPage::default());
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
        assert_eq!(s, FolderStats { files: 3, bytes: 150, last_modified_ms: Some(5_000), truncated: false });
    }

    #[test]
    fn bom_is_tolerated() {
        let xml = "\u{feff}<EnumerationResults><Blobs></Blobs></EnumerationResults>";
        assert_eq!(parse_list_blobs_xml(xml).unwrap(), ListPage::default());
    }
}
