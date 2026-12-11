//! Hierarchical blob listing ("folders") via the List Blobs REST API with
//! `delimiter=/`. Spec:
//! <https://learn.microsoft.com/rest/api/storageservices/list-blobs>

use azure_core::{
    error::{CheckSuccessOptions, ErrorKind},
    http::{Context, Method, PipelineSendOptions, Request},
};
use serde::{Deserialize, Serialize};

use crate::client::{AccountClient, SERVICE_VERSION};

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
    #[serde(rename = "Properties")]
    properties: PropertiesXml,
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

/// Parse a List Blobs response body.
pub fn parse_list_blobs_xml(xml: &str) -> Result<ListPage, quick_xml::DeError> {
    // Strip a UTF-8 BOM if present.
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    let r: EnumerationResults = quick_xml::de::from_str(xml)?;
    let mut page = ListPage { next_marker: non_empty(r.next_marker), ..Default::default() };
    for item in r.blobs.items {
        match item {
            ItemXml::BlobPrefix(p) => page.folders.push(p.name.decoded()),
            ItemXml::Blob(b) => page.blobs.push(BlobEntry {
                name: b.name.decoded(),
                size: b.properties.content_length.unwrap_or(0),
                last_modified_ms: b.properties.last_modified.as_deref().and_then(http_date_to_ms),
                content_type: non_empty(b.properties.content_type),
                access_tier: non_empty(b.properties.access_tier),
            }),
        }
    }
    Ok(page)
}

/// List one page of the "folder" `prefix` (empty = container root; otherwise
/// should end with `/`).
pub async fn list_folder(
    client: &AccountClient,
    container: &str,
    prefix: &str,
    marker: Option<&str>,
    max_results: u32,
) -> azure_core::Result<ListPage> {
    let mut url = client.container_url(container);
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("restype", "container").append_pair("comp", "list").append_pair("delimiter", "/");
        q.append_pair("maxresults", &max_results.to_string());
        if !prefix.is_empty() {
            q.append_pair("prefix", prefix);
        }
        if let Some(m) = marker.filter(|m| !m.is_empty()) {
            q.append_pair("marker", m);
        }
    }
    let mut request = Request::new(url, Method::Get);
    request.insert_header("x-ms-version", SERVICE_VERSION);
    let rsp = client
        .pipeline()
        .send(
            &Context::new(),
            &mut request,
            Some(PipelineSendOptions { check_success: CheckSuccessOptions { success_codes: &[200] }, ..Default::default() }),
        )
        .await?;
    let body = rsp.into_body();
    let text = std::str::from_utf8(body.as_ref())
        .map_err(|e| azure_core::Error::with_message(ErrorKind::DataConversion, format!("list response not UTF-8: {e}")))?;
    parse_list_blobs_xml(text)
        .map_err(|e| azure_core::Error::with_message(ErrorKind::DataConversion, format!("could not parse list response: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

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
            }
        );
        assert_eq!(p.blobs[1].name, "photos/\u{fffe}odd.txt");
        assert_eq!(p.blobs[1].size, 0);
        assert_eq!(p.blobs[1].content_type, None);
        assert_eq!(p.next_marker.as_deref(), Some("2!abc"));
    }

    #[test]
    fn empty_container_and_empty_marker() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?><EnumerationResults ContainerName="c"><Blobs /><NextMarker /></EnumerationResults>"#;
        assert_eq!(parse_list_blobs_xml(xml).unwrap(), ListPage::default());
    }

    #[test]
    fn bom_is_tolerated() {
        let xml = "\u{feff}<EnumerationResults><Blobs></Blobs></EnumerationResults>";
        assert_eq!(parse_list_blobs_xml(xml).unwrap(), ListPage::default());
    }
}
