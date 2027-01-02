//! OneDrive and SharePoint Online backend: [`GraphClient`] implements
//! [`Storage`] over the Microsoft Graph drive API. Both are the same API;
//! they differ only in which drives an account shows.
//!
//! How Graph maps onto the interface:
//! - A container is a drive: the user's OneDrive, or a document library of a
//!   SharePoint site. Drives are listed by name and addressed by id; they
//!   cannot be created or deleted from here.
//! - Folders are real: rename and move are one request, deleting a folder
//!   deletes its contents, and an empty folder needs no placeholder.
//! - Deleted items go to the drive's recycle bin; restoring is done there.
//! - There is no recursive listing, so "everything under a folder" walks the
//!   tree one folder per page (see [`Walk`]).
//! - Upload: files <= `SIMPLE_UPLOAD_MAX` in one request; larger files through
//!   an upload session, `CHUNK_SIZE` at a time, in order. An interrupted one
//!   continues from the first byte Graph is still waiting for.
//!
//! Spec: <https://learn.microsoft.com/graph/api/resources/onedrive>

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use reqwest::{header, Method, RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    auth::entra::EntraCredential,
    backends::upload::{guess_content_type, read_block_async, Flow, PacedBody},
    storage::{
        check, content_range, is_busy, unless_cancelled, BlobEntry, BlobProperties, ByteStream, CancelToken, ContinueFrom, DeletePolicy, Download,
        ErrorKind, Features, FileVersion, LinkRequest, LinkRules, ListPage, ProgressFn, Result, SessionSlot, ShareLink, Storage,
        StorageError, TransferError, UploadSession,
    },
    time::{ms_to_rfc3339, now_ms, rfc3339_to_ms},
};

pub const GRAPH_BASE: &str = "https://graph.microsoft.com/v1.0";
/// Largest file Graph takes in a single PUT.
pub const SIMPLE_UPLOAD_MAX: u64 = 4 * 1024 * 1024;
/// Upload-session chunk; must be a multiple of 320 KiB.
pub const CHUNK_SIZE: u64 = 32 * 320 * 1024;
/// Graph returns at most this many children per page.
const MAX_PAGE: u32 = 999;
/// Tries for a request Graph asks to be repeated (throttling, busy).
const MAX_ATTEMPTS: u32 = 5;
const MAX_RETRY_WAIT: Duration = Duration::from_secs(30);
const COPY_POLL: Duration = Duration::from_millis(500);
const COPY_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const ITEM_FIELDS: &str = "id,name,size,eTag,webUrl,createdDateTime,lastModifiedDateTime,file,folder";

/// Where access tokens come from (the signed-in session; fixed in tests).
#[async_trait]
pub trait TokenSource: Send + Sync {
    async fn token(&self) -> Result<String>;
}

#[async_trait]
impl TokenSource for EntraCredential {
    async fn token(&self) -> Result<String> {
        // Unless Entra ID can't be reached, a failure means the sign-in can't be continued.
        self.access_token().await.map_err(|e| {
            let kind = if e.is_network() { ErrorKind::Interrupted } else { ErrorKind::Auth };
            StorageError::new(kind, e.to_string()).with_source(e)
        })
    }
}

/// Which drives an account shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveSet {
    /// The signed-in user's own drives (OneDrive).
    Mine,
    /// The document libraries of one SharePoint site.
    Site { site_id: String },
}

pub struct GraphClient {
    http: reqwest::Client,
    token: Arc<dyn TokenSource>,
    base: String,
    drives: DriveSet,
    /// Drive ids by the name shown to the user.
    drive_ids: Mutex<HashMap<String, String>>,
    /// Ids of folders known to exist, by (drive id, path). Emptied whenever
    /// this client deletes or moves something.
    folder_ids: Mutex<HashMap<(String, String), String>>,
}

// ---- Graph JSON ----

#[derive(Deserialize)]
struct Collection<T> {
    #[serde(default = "Vec::new")]
    value: Vec<T>,
    #[serde(rename = "@odata.nextLink", default)]
    next_link: Option<String>,
}

#[derive(Deserialize)]
struct Drive {
    id: String,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    e_tag: Option<String>,
    #[serde(default)]
    web_url: Option<String>,
    #[serde(default)]
    created_date_time: Option<String>,
    #[serde(default)]
    last_modified_date_time: Option<String>,
    #[serde(default)]
    file: Option<FileFacet>,
    #[serde(default)]
    folder: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileFacet {
    #[serde(default)]
    mime_type: Option<String>,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Deserialize)]
struct ErrorDetail {
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewUpload {
    upload_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadStatus {
    #[serde(default)]
    next_expected_ranges: Vec<String>,
}

#[derive(Deserialize)]
struct CopyStatus {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    error: Option<ErrorDetail>,
}

/// What `createLink` answers with: the permission behind the link.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LinkPermission {
    #[serde(default)]
    expiration_date_time: Option<String>,
    link: SharingLink,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SharingLink {
    web_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemVersion {
    id: String,
    #[serde(default)]
    last_modified_date_time: Option<String>,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    last_modified_by: Option<IdentitySet>,
}

#[derive(Deserialize)]
struct IdentitySet {
    #[serde(default)]
    user: Option<Identity>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    #[serde(default)]
    display_name: Option<String>,
}

/// A SharePoint site, as Graph describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    pub id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub web_url: Option<String>,
}

const SITE_FIELDS: &str = "id,displayName,webUrl";

/// Progress of a recursive listing: Graph lists one folder at a time, so the
/// marker between pages carries the folders still to visit.
#[derive(Serialize, Deserialize)]
struct Walk {
    /// Folder being listed (a prefix: empty, or ending in `/`).
    current: String,
    /// Rest of `current`, if one request didn't return it all.
    next_link: Option<String>,
    /// Folders found but not listed yet.
    pending: Vec<String>,
}

// ---- paths and times ----

/// Percent-encode one path segment.
fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for b in segment.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn encode_path(path: &str) -> String {
    path.split('/').filter(|s| !s.is_empty()).map(encode_segment).collect::<Vec<_>>().join("/")
}

/// Undo percent-encoding (invalid sequences are kept as they are).
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `a/b/c.txt` -> (`a/b`, `c.txt`); `c.txt` -> (``, `c.txt`). Trailing
/// slashes are ignored, so a folder prefix splits the same way.
fn split_parent(path: &str) -> (&str, &str) {
    let t = path.trim_matches('/');
    match t.rfind('/') {
        Some(i) => (&t[..i], &t[i + 1..]),
        None => ("", t),
    }
}

// ---- errors ----

fn network_error(e: reqwest::Error) -> StorageError {
    // Upload and download addresses need no sign-in: never show them.
    let e = e.without_url();
    StorageError::new(ErrorKind::Interrupted, format!("could not reach Microsoft Graph: {e}")).with_source(e)
}

/// Turn a failed response into an error with Graph's own code and message.
async fn response_error(rsp: Response) -> StorageError {
    let status = rsp.status();
    let detail = rsp.json::<ErrorBody>().await.ok().map(|b| b.error);
    let code = detail.as_ref().map(|d| d.code.as_str()).unwrap_or("");
    let kind = if status == StatusCode::UNAUTHORIZED || code == "InvalidAuthenticationToken" {
        ErrorKind::Auth
    } else if status == StatusCode::NOT_FOUND || code == "itemNotFound" {
        ErrorKind::NotFound
    } else if status == StatusCode::CONFLICT || code == "nameAlreadyExists" {
        ErrorKind::AlreadyExists
    } else if status == StatusCode::RANGE_NOT_SATISFIABLE {
        ErrorKind::Changed
    } else if is_busy(status.as_u16()) {
        ErrorKind::Interrupted
    } else {
        ErrorKind::Other
    };
    let message = match &detail {
        Some(d) if !d.message.is_empty() && !d.code.is_empty() => format!("{} ({})", d.message, d.code),
        Some(d) if !d.message.is_empty() => d.message.clone(),
        Some(d) if !d.code.is_empty() => format!("{} (HTTP {})", d.code, status.as_u16()),
        _ => format!("the request failed (HTTP {})", status.as_u16()),
    };
    StorageError::new(kind, message)
}

fn retry_wait(rsp: &Response, attempt: u32) -> Duration {
    let asked = rsp
        .headers()
        .get(header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    asked.unwrap_or_else(|| Duration::from_secs(1 << attempt.min(4))).min(MAX_RETRY_WAIT)
}

/// Send, repeating when Graph says to try again later (throttled or busy).
/// `make` builds the request afresh for each try.
async fn send_with_retry(make: impl Fn() -> RequestBuilder) -> Result<Response> {
    let mut attempt = 0;
    loop {
        let rsp = make().send().await.map_err(network_error)?;
        let status = rsp.status();
        let again = matches!(
            status,
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT
        );
        attempt += 1;
        if again && attempt < MAX_ATTEMPTS {
            tokio::time::sleep(retry_wait(&rsp, attempt)).await;
            continue;
        }
        if status.is_success() {
            return Ok(rsp);
        }
        return Err(response_error(rsp).await);
    }
}

/// Send a request with `data` as its body (see [`send_with_retry`]), no faster
/// than the user allows.
async fn send_data(data: Bytes, make: impl Fn(reqwest::Body) -> RequestBuilder) -> Result<Response> {
    let flow = Flow::new();
    let sent = send_with_retry(|| {
        let body = PacedBody::new(data.clone(), flow.clone());
        make(reqwest::Body::wrap_stream(body)).header(header::CONTENT_LENGTH, data.len())
    });
    let sent = flow.watch(sent).await;
    sent.unwrap_or_else(|| Err(StorageError::new(ErrorKind::Interrupted, "the upload stalled")))
}

impl GraphClient {
    pub fn new(token: Arc<dyn TokenSource>, drives: DriveSet) -> Self {
        Self::with_base(token, drives, GRAPH_BASE)
    }

    /// A client for another Graph endpoint (national clouds, tests).
    pub fn with_base(token: Arc<dyn TokenSource>, drives: DriveSet, base: &str) -> Self {
        Self {
            http: reqwest::Client::new(),
            token,
            base: base.trim_end_matches('/').to_string(),
            drives,
            drive_ids: Mutex::new(HashMap::new()),
            folder_ids: Mutex::new(HashMap::new()),
        }
    }

    /// An authorised request to a Graph URL.
    async fn call(&self, method: Method, url: &str, body: Option<serde_json::Value>) -> Result<Response> {
        let token = self.token.token().await?;
        send_with_retry(|| {
            let rq = self.http.request(method.clone(), url).bearer_auth(&token);
            match &body {
                Some(b) => rq.json(b),
                None => rq,
            }
        })
        .await
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        let rsp = self.call(Method::GET, url, None).await?;
        rsp.json::<T>().await.map_err(|e| StorageError::other(format!("unexpected answer from Microsoft Graph: {e}")))
    }

    /// Look a site up by its address, e.g. `https://contoso.sharepoint.com/sites/Team`.
    pub async fn resolve_site(&self, site_url: &str) -> Result<Site> {
        let text = site_url.trim();
        let with_scheme = if text.contains("://") { text.to_string() } else { format!("https://{text}") };
        let url = url::Url::parse(&with_scheme)
            .ok()
            .filter(|u| u.host_str().is_some())
            .ok_or_else(|| StorageError::other("site address is not a valid web address"))?;
        let host = url.host_str().unwrap_or_default();
        // The parsed path is already percent-encoded; decode it so it is encoded once.
        let path = encode_path(&percent_decode(url.path()));
        let target = if path.is_empty() {
            format!("{}/sites/{host}?$select={SITE_FIELDS}", self.base)
        } else {
            format!("{}/sites/{host}:/{path}?$select={SITE_FIELDS}", self.base)
        };
        self.get_json(&target).await
    }

    /// The sites the signed-in user follows.
    pub async fn followed_sites(&self) -> Result<Vec<Site>> {
        let page: Collection<Site> = self.get_json(&format!("{}/me/followedSites?$select={SITE_FIELDS}", self.base)).await?;
        Ok(page.value)
    }

    /// Sites matching some words, best matches first; only the first page.
    pub async fn search_sites(&self, words: &str) -> Result<Vec<Site>> {
        let url = format!("{}/sites?search={}&$select={SITE_FIELDS}", self.base, encode_segment(words.trim()));
        let page: Collection<Site> = self.get_json(&url).await?;
        Ok(page.value)
    }

    /// Id of the drive shown as `name`.
    async fn drive_id(&self, name: &str) -> Result<String> {
        let known = |c: &Self| c.drive_ids.lock().expect("drive ids lock").get(name).cloned();
        if let Some(id) = known(self) {
            return Ok(id);
        }
        self.list_roots().await?;
        known(self).ok_or_else(|| StorageError::new(ErrorKind::NotFound, format!("no drive named {name}")))
    }

    /// URL of an item by path, optionally one of its sub-resources
    /// (`children`, `content`, `copy`, ...).
    fn item_url(&self, drive_id: &str, path: &str, sub: &str) -> String {
        let root = format!("{}/drives/{}/root", self.base, encode_segment(drive_id));
        let path = encode_path(path);
        match (path.is_empty(), sub.is_empty()) {
            (true, true) => root,
            (true, false) => format!("{root}/{sub}"),
            (false, true) => format!("{root}:/{path}"),
            (false, false) => format!("{root}:/{path}:/{sub}"),
        }
    }

    async fn item(&self, drive_id: &str, path: &str) -> Result<Item> {
        self.get_json(&format!("{}?$select={ITEM_FIELDS}", self.item_url(drive_id, path, ""))).await
    }

    /// Content of a file from `offset` on (`None` = all of it).
    async fn content(&self, url: &str, offset: Option<u64>) -> Result<Download> {
        let token = self.token.token().await?;
        // Graph answers with a redirect to a pre-authorised download address,
        // which gets these headers too (but not the token).
        let rsp = send_with_retry(|| {
            // Never compressed on the way: offsets count the file's own bytes.
            let rq = self.http.get(url).bearer_auth(&token).header(header::ACCEPT_ENCODING, "identity");
            match offset {
                Some(n) => rq.header(header::RANGE, format!("bytes={n}-")),
                None => rq,
            }
        })
        .await?;
        let text = |name| rsp.headers().get(name).and_then(|v| v.to_str().ok());
        let range = if rsp.status() == StatusCode::PARTIAL_CONTENT { text(header::CONTENT_RANGE).and_then(content_range) } else { None };
        let encoded = rsp.headers().contains_key(header::CONTENT_ENCODING);
        Ok(Download {
            start: range.map_or(0, |(start, _)| start),
            size: range.map(|(_, total)| total).or(if encoded { None } else { rsp.content_length() }),
            etag: text(header::ETAG).map(str::to_owned),
            body: rsp
                .bytes_stream()
                .map_err(|e| {
                    let e = e.without_url();
                    StorageError::new(ErrorKind::Interrupted, format!("download interrupted: {e}")).with_source(e)
                })
                .boxed(),
        })
    }

    fn forget_folders(&self) {
        self.folder_ids.lock().expect("folder ids lock").clear();
    }

    /// Id of the folder at `path`, creating it (and its parents) if missing.
    async fn ensure_folder(&self, drive_id: &str, path: &str) -> Result<String> {
        let path = path.trim_matches('/');
        let key = (drive_id.to_string(), path.to_string());
        if let Some(id) = self.folder_ids.lock().expect("folder ids lock").get(&key) {
            return Ok(id.clone());
        }
        let id = match self.item(drive_id, path).await {
            Ok(item) => item.id,
            Err(e) if e.kind() == ErrorKind::NotFound && !path.is_empty() => {
                let (parent, name) = split_parent(path);
                // Parents first; boxed because the future refers to itself.
                Box::pin(self.ensure_folder(drive_id, parent)).await?;
                match self.create_folder_item(drive_id, parent, name).await {
                    Ok(item) => item.id,
                    // Someone else just created it.
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => self.item(drive_id, path).await?.id,
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        };
        self.folder_ids.lock().expect("folder ids lock").insert(key, id.clone());
        Ok(id)
    }

    async fn create_folder_item(&self, drive_id: &str, parent: &str, name: &str) -> Result<Item> {
        let body = json!({ "name": name, "folder": {}, "@microsoft.graph.conflictBehavior": "fail" });
        let rsp = self.call(Method::POST, &self.item_url(drive_id, parent, "children"), Some(body)).await?;
        rsp.json().await.map_err(|e| StorageError::other(format!("unexpected answer from Microsoft Graph: {e}")))
    }

    /// One request's worth of a folder's children, as files and sub-folders.
    /// `page_url` continues an earlier request.
    async fn children(&self, drive_id: &str, prefix: &str, page_url: Option<&str>, top: u32) -> Result<(Vec<Item>, Option<String>)> {
        let url = match page_url {
            Some(u) if u.starts_with(&self.base) => u.to_string(),
            Some(_) => return Err(StorageError::other("listing marker does not belong to this account")),
            None => format!(
                "{}?$top={}&$select={ITEM_FIELDS}",
                self.item_url(drive_id, prefix, "children"),
                top.clamp(1, MAX_PAGE)
            ),
        };
        let page: Collection<Item> = self.get_json(&url).await?;
        Ok((page.value, page.next_link))
    }

    /// Wait for a copy Graph accepted to finish. The monitor URL carries its
    /// own authorisation.
    async fn wait_for_copy(&self, monitor: &str, what: &str) -> Result<()> {
        let started = std::time::Instant::now();
        loop {
            let rsp = send_with_retry(|| self.http.get(monitor)).await?;
            let status: CopyStatus = rsp.json().await.unwrap_or(CopyStatus { status: None, error: None });
            match status.status.as_deref() {
                // No status at all: the monitor has redirected to the finished item.
                None | Some("completed") => return Ok(()),
                Some("failed") => {
                    let why = status.error.map(|e| e.message).filter(|m| !m.is_empty()).unwrap_or_else(|| "no reason given".into());
                    return Err(StorageError::other(format!("copy of {what} failed: {why}")));
                }
                _ if started.elapsed() > COPY_TIMEOUT => return Err(StorageError::other(format!("copy of {what} timed out"))),
                _ => tokio::time::sleep(COPY_POLL).await,
            }
        }
    }

    async fn upload_small(&self, drive_id: &str, name: &str, data: Bytes, content_type: &str) -> Result<()> {
        let url = format!("{}?@microsoft.graph.conflictBehavior=replace", self.item_url(drive_id, name, "content"));
        let token = self.token.token().await?;
        send_data(data, |body| self.http.put(&url).bearer_auth(&token).header(header::CONTENT_TYPE, content_type).body(body)).await?;
        Ok(())
    }

    /// The first byte an upload session is still waiting for; `None` when
    /// the session is gone.
    async fn next_byte(&self, upload_url: &str) -> Result<Option<u64>> {
        let rsp = match send_with_retry(|| self.http.get(upload_url)).await {
            Ok(r) => r,
            // Finished, cancelled or expired: Graph answers 404, SharePoint
            // also 401 or 410. Anything but a passing problem means a new one.
            Err(e) if e.kind() == ErrorKind::Interrupted => return Err(e),
            Err(_) => return Ok(None),
        };
        let Ok(status) = rsp.json::<UploadStatus>().await else { return Ok(None) };
        Ok(status.next_expected_ranges.first().and_then(|r| r.split('-').next()?.trim().parse().ok()))
    }

    /// Send a file through an upload session from `offset` on, in order, one
    /// chunk at a time.
    #[allow(clippy::too_many_arguments)]
    async fn upload_in_chunks(
        &self,
        upload_url: &str,
        path: &Path,
        mut offset: u64,
        size: u64,
        session: &SessionSlot,
        progress: &ProgressFn,
        cancel: &CancelToken,
    ) -> std::result::Result<(), TransferError> {
        while offset < size {
            check(cancel)?;
            let len = (size - offset).min(CHUNK_SIZE);
            let data = Bytes::from(read_block_async(path.to_path_buf(), offset, len as usize).await?);
            check(cancel)?;
            let range = format!("bytes {offset}-{}/{size}", offset + len - 1);
            // The upload URL carries its own authorisation.
            let put = send_data(data, |body| self.http.put(upload_url).header(header::CONTENT_RANGE, &range).body(body));
            // Cancelled or not, the outer result; the inner one is Graph's.
            let sent = unless_cancelled(cancel, async { Ok::<_, StorageError>(put.await) }).await?;
            if let Err(e) = sent {
                return Err(match e.kind() {
                    // The session ended: another try starts a new one.
                    ErrorKind::NotFound | ErrorKind::Auth => {
                        session.set(None);
                        e.with_kind(ErrorKind::Interrupted)
                    }
                    // Graph already has this chunk: another try asks where to go on.
                    ErrorKind::Changed => e.with_kind(ErrorKind::Interrupted),
                    _ => e,
                }
                .into());
            }
            progress(len);
            offset += len;
        }
        Ok(())
    }
}

fn entry(prefix: &str, item: &Item, is_directory: bool) -> BlobEntry {
    BlobEntry {
        name: format!("{prefix}{}", item.name),
        size: if is_directory { 0 } else { item.size.unwrap_or(0) },
        last_modified_ms: item.last_modified_date_time.as_deref().and_then(rfc3339_to_ms),
        content_type: item.file.as_ref().and_then(|f| f.mime_type.clone()),
        access_tier: None,
        deleted: false,
        remaining_retention_days: None,
        is_directory,
    }
}

#[async_trait]
impl Storage for GraphClient {
    async fn list_roots(&self) -> Result<Vec<String>> {
        let mut url = match &self.drives {
            DriveSet::Mine => format!("{}/me/drives?$select=id,name", self.base),
            DriveSet::Site { site_id } => format!("{}/sites/{}/drives?$select=id,name", self.base, encode_segment(site_id)),
        };
        let mut ids: HashMap<String, String> = HashMap::new();
        let mut names = Vec::new();
        loop {
            let page: Collection<Drive> = self.get_json(&url).await?;
            for d in page.value {
                let base_name = d.name.filter(|n| !n.is_empty()).unwrap_or_else(|| "Drive".to_string());
                // Names are how drives are addressed here, so make each unique.
                let mut name = base_name.clone();
                let mut n = 2;
                while ids.contains_key(&name) {
                    name = format!("{base_name} ({n})");
                    n += 1;
                }
                ids.insert(name.clone(), d.id);
                names.push(name);
            }
            match page.next_link {
                Some(next) if next.starts_with(&self.base) => url = next,
                _ => break,
            }
        }
        *self.drive_ids.lock().expect("drive ids lock") = ids;
        Ok(names)
    }

    async fn create_root(&self, _name: &str) -> Result<()> {
        Err(StorageError::other("drives and document libraries can't be created from this app"))
    }

    async fn delete_root(&self, _name: &str) -> Result<()> {
        Err(StorageError::other("drives and document libraries can't be deleted from this app"))
    }

    async fn list_folder(
        &self,
        container: &str,
        prefix: &str,
        marker: Option<&str>,
        max_results: u32,
        _include_deleted: bool,
    ) -> Result<ListPage> {
        let drive = self.drive_id(container).await?;
        let (items, next) = self.children(&drive, prefix, marker.filter(|m| !m.is_empty()), max_results).await?;
        let mut page = ListPage { next_marker: next, ..ListPage::default() };
        for item in &items {
            if item.folder.is_some() {
                page.folders.push(format!("{prefix}{}/", item.name));
            } else {
                page.blobs.push(entry(prefix, item, false));
            }
        }
        Ok(page)
    }

    async fn list_flat_page(
        &self,
        container: &str,
        prefix: &str,
        _include_deleted: bool,
        marker: Option<&str>,
        max_results: Option<u32>,
    ) -> Result<ListPage> {
        let drive = self.drive_id(container).await?;
        let first = marker.is_none();
        let mut walk: Walk = match marker {
            Some(m) => serde_json::from_str(m).map_err(|_| StorageError::other("listing marker is not valid"))?,
            None => Walk { current: prefix.to_string(), next_link: None, pending: Vec::new() },
        };
        let listed = self.children(&drive, &walk.current, walk.next_link.as_deref(), max_results.unwrap_or(MAX_PAGE)).await;
        let (items, next) = match listed {
            Ok(page) => page,
            // Nothing is under a folder that doesn't exist.
            Err(e) if first && e.kind() == ErrorKind::NotFound => return Ok(ListPage::default()),
            Err(e) => return Err(e),
        };
        let mut page = ListPage::default();
        for item in &items {
            let is_folder = item.folder.is_some();
            page.blobs.push(entry(&walk.current, item, is_folder));
            if is_folder {
                walk.pending.push(format!("{}{}/", walk.current, item.name));
            }
        }
        walk.next_link = next;
        if walk.next_link.is_none() {
            match walk.pending.pop() {
                Some(folder) => walk.current = folder,
                None => return Ok(page), // every folder listed
            }
        }
        page.next_marker = Some(serde_json::to_string(&walk).expect("walk serialises"));
        Ok(page)
    }

    fn ignores_case(&self) -> bool {
        true
    }

    async fn exists(&self, container: &str, name: &str) -> Result<bool> {
        let drive = self.drive_id(container).await?;
        match self.call(Method::GET, &format!("{}?$select=id", self.item_url(&drive, name, "")), None).await {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    async fn properties(&self, container: &str, name: &str) -> Result<BlobProperties> {
        let drive = self.drive_id(container).await?;
        let item = self.item(&drive, name).await?;
        Ok(BlobProperties {
            name: name.to_string(),
            url: item.web_url.clone().unwrap_or_default(),
            size: item.size,
            content_type: item.file.as_ref().and_then(|f| f.mime_type.clone()),
            content_encoding: None,
            content_language: None,
            content_disposition: None,
            cache_control: None,
            content_md5: None,
            etag: item.e_tag.clone(),
            created_ms: item.created_date_time.as_deref().and_then(rfc3339_to_ms),
            last_modified_ms: item.last_modified_date_time.as_deref().and_then(rfc3339_to_ms),
            blob_type: None,
            access_tier: None,
            access_tier_inferred: None,
            archive_status: None,
            lease_state: None,
            lease_status: None,
            server_encrypted: None,
            version_id: None,
            metadata: Default::default(),
        })
    }

    async fn delete_policy(&self) -> DeletePolicy {
        DeletePolicy {
            known: true,
            soft_delete_enabled: false,
            retention_days: None,
            allow_permanent_delete: false,
            recycle_bin: true,
        }
    }

    async fn delete(&self, container: &str, name: &str) -> Result<()> {
        let drive = self.drive_id(container).await?;
        self.forget_folders();
        self.call(Method::DELETE, &self.item_url(&drive, name, ""), None).await?;
        Ok(())
    }

    async fn copy(&self, src_container: &str, from: &str, dest_container: &str, to: &str) -> Result<()> {
        let src_drive = self.drive_id(src_container).await?;
        let dest_drive = self.drive_id(dest_container).await?;
        let (parent, name) = split_parent(to);
        let url = format!("{}?@microsoft.graph.conflictBehavior=replace", self.item_url(&src_drive, from, "copy"));
        let start = |parent_id: String| {
            let body = json!({ "parentReference": { "driveId": dest_drive, "id": parent_id }, "name": name });
            self.call(Method::POST, &url, Some(body))
        };
        let rsp = match start(self.ensure_folder(&dest_drive, parent).await?).await {
            Ok(rsp) => rsp,
            // A remembered folder id may be stale (deleted elsewhere): look again once.
            Err(e) if e.kind() == ErrorKind::NotFound => {
                self.forget_folders();
                start(self.ensure_folder(&dest_drive, parent).await?).await?
            }
            Err(e) => return Err(e),
        };
        // Accepted: the copy runs on the service and is watched to its end.
        match rsp.headers().get(header::LOCATION).and_then(|v| v.to_str().ok()) {
            Some(monitor) if rsp.status() == StatusCode::ACCEPTED => {
                let monitor = monitor.to_string();
                self.wait_for_copy(&monitor, from).await
            }
            _ => Ok(()),
        }
    }

    fn features(&self) -> Features {
        Features {
            share_links: Some(LinkRules {
                max_days: None,
                folders: true,
                organization: true,
                cancel_hint: "To end it sooner, remove the link under \"Manage access\" in OneDrive or SharePoint on the web.".into(),
            }),
            versions: true,
            ..Features::default()
        }
    }

    async fn share_link(&self, container: &str, name: &str, request: &LinkRequest) -> Result<ShareLink> {
        let drive = self.drive_id(container).await?;
        let lifetime = i64::try_from(request.lifetime.as_millis()).map_err(|_| StorageError::other("that is too long"))?;
        let body = json!({
            "type": "view",
            "scope": if request.organization { "organization" } else { "anonymous" },
            "expirationDateTime": ms_to_rfc3339(now_ms() + lifetime),
        });
        let rsp = self.call(Method::POST, &self.item_url(&drive, name, "createLink"), Some(body)).await?;
        let made: LinkPermission =
            rsp.json().await.map_err(|e| StorageError::other(format!("unexpected answer from Microsoft Graph: {e}")))?;
        // An existing link of the same kind comes back as it is, so its own
        // expiry counts, not the one asked for.
        let expires_ms = match made.expiration_date_time.as_deref().filter(|t| !t.is_empty()) {
            Some(t) => Some(rfc3339_to_ms(t).ok_or_else(|| StorageError::other(format!("could not read the link's expiry: {t}")))?),
            None => None,
        };
        // Graph writes "no expiry" as year 1 in places.
        Ok(ShareLink { url: made.link.web_url, expires_ms: expires_ms.filter(|ms| *ms > 0) })
    }

    async fn list_versions(&self, container: &str, name: &str) -> Result<Vec<FileVersion>> {
        let drive = self.drive_id(container).await?;
        let mut url = self.item_url(&drive, name, "versions");
        let mut out: Vec<FileVersion> = Vec::new();
        loop {
            let page: Collection<ItemVersion> = self.get_json(&url).await?;
            for v in page.value {
                out.push(FileVersion {
                    id: v.id,
                    current: out.is_empty(), // newest first
                    snapshot: false,
                    last_modified_ms: v.last_modified_date_time.as_deref().and_then(rfc3339_to_ms),
                    size: v.size,
                    access_tier: None,
                    modified_by: v.last_modified_by.and_then(|b| b.user).and_then(|u| u.display_name),
                });
            }
            match page.next_link {
                Some(next) if next.starts_with(&self.base) => url = next,
                _ => return Ok(out),
            }
        }
    }

    async fn restore_version(&self, container: &str, name: &str, version: &str) -> Result<()> {
        let drive = self.drive_id(container).await?;
        let sub = format!("versions/{}/restoreVersion", encode_segment(version));
        self.call(Method::POST, &self.item_url(&drive, name, &sub), Some(json!({}))).await?;
        Ok(())
    }

    async fn download_version(&self, container: &str, name: &str, version: &str) -> Result<ByteStream> {
        let drive = self.drive_id(container).await?;
        let sub = format!("versions/{}/content", encode_segment(version));
        Ok(self.content(&self.item_url(&drive, name, &sub), None).await?.body)
    }

    async fn has_real_folders(&self, _container: &str) -> Result<bool> {
        Ok(true)
    }

    async fn rename_path(&self, container: &str, from: &str, to: &str, overwrite: bool) -> Result<()> {
        let drive = self.drive_id(container).await?;
        let (parent, name) = split_parent(to);
        let parent_id = self.ensure_folder(&drive, parent).await?;
        self.forget_folders();
        let behaviour = if overwrite { "replace" } else { "fail" };
        let url = format!("{}?@microsoft.graph.conflictBehavior={behaviour}", self.item_url(&drive, from, ""));
        let body = json!({ "name": name, "parentReference": { "id": parent_id } });
        self.call(Method::PATCH, &url, Some(body)).await?;
        Ok(())
    }

    async fn create_directory(&self, container: &str, path: &str) -> Result<()> {
        let drive = self.drive_id(container).await?;
        let (parent, name) = split_parent(path);
        self.create_folder_item(&drive, parent, name).await?;
        Ok(())
    }

    async fn delete_directory(&self, container: &str, path: &str) -> Result<()> {
        self.delete(container, path).await
    }

    async fn create_empty_file(&self, container: &str, name: &str) -> Result<()> {
        let drive = self.drive_id(container).await?;
        self.upload_small(&drive, name, Bytes::new(), guess_content_type(Path::new(name))).await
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
        check(cancel)?;
        let size = tokio::fs::metadata(path).await.map_err(TransferError::io(path))?.len();
        let known = match session.get() {
            Some(s) => self.next_byte(&s.id).await?.map(|at| (s.id, at)),
            None => None,
        };
        if let Some((url, offset)) = known {
            progress(offset);
            return self.upload_in_chunks(&url, path, offset, size, session, &progress, cancel).await.map(|()| size);
        }

        let drive = self.drive_id(container).await?;
        // Folders on the way must exist before a file can be put in them.
        self.ensure_folder(&drive, split_parent(name).0).await?;

        if size <= SIMPLE_UPLOAD_MAX {
            let data = read_block_async(path.to_path_buf(), 0, size as usize).await?;
            check(cancel)?;
            unless_cancelled(cancel, self.upload_small(&drive, name, data.into(), guess_content_type(path))).await?;
            progress(size);
            return Ok(size);
        }

        let body = json!({ "item": { "@microsoft.graph.conflictBehavior": "replace" } });
        let started: NewUpload = self
            .call(Method::POST, &self.item_url(&drive, name, "createUploadSession"), Some(body))
            .await?
            .json()
            .await
            .map_err(|e| StorageError::other(format!("unexpected answer from Microsoft Graph: {}", e.without_url())))?;
        // Whoever has this address can write the file, without signing in.
        session.set(Some(UploadSession { id: started.upload_url.clone(), secret: true }));
        self.upload_in_chunks(&started.upload_url, path, 0, size, session, &progress, cancel).await.map(|()| size)
    }

    async fn discard_upload(&self, _container: &str, _name: &str, session: &UploadSession) {
        let _ = self.http.delete(&session.id).send().await;
    }

    async fn download_from(&self, container: &str, name: &str, from: Option<&ContinueFrom>) -> Result<Download> {
        let drive = self.drive_id(container).await?;
        self.content(&self.item_url(&drive, name, "content"), from.map(|f| f.offset)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_encoded_per_segment() {
        assert_eq!(encode_path("dir one/a#b%.txt"), "dir%20one/a%23b%25.txt");
        assert_eq!(encode_path("/a//b/"), "a/b");
        assert_eq!(encode_path("é"), "%C3%A9");
        assert_eq!(percent_decode("/sites/Team%20A/%zz%"), "/sites/Team A/%zz%");
        assert_eq!(split_parent("a/b/c.txt"), ("a/b", "c.txt"));
        assert_eq!(split_parent("a/b/"), ("a", "b"));
        assert_eq!(split_parent("c.txt"), ("", "c.txt"));
    }

    #[test]
    fn chunk_size_is_a_multiple_of_320_kib() {
        assert_eq!(CHUNK_SIZE % (320 * 1024), 0);
    }
}
