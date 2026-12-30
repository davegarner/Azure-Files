//! Amazon S3 backend (and S3-compatible services given a custom endpoint):
//! [`S3Client`] implements [`Storage`] with the official AWS SDK.
//!
//! How S3 maps onto the interface:
//! - A container is a bucket. Folders are name prefixes only, so the default
//!   "no real folders" behaviour applies: rename and move are copy + delete,
//!   and an empty folder is kept visible by a placeholder file.
//! - Deletes are not recoverable from here. Where a bucket has versioning on,
//!   earlier versions of a file that still exists can be listed and restored.
//! - Share links are presigned URLs, which S3 limits to 7 days.
//! - Buckets live in regions. Against AWS itself each bucket is looked up
//!   once and then addressed in its own region; with a custom endpoint there
//!   is only that endpoint.
//! - Upload: files <= `PART_SIZE` in one request; larger files as a multipart
//!   upload, `PARALLEL_PARTS` parts at a time. An interrupted one continues
//!   with the parts S3 doesn't have yet, or is aborted when given up.

mod details;

use std::{
    collections::{HashMap, HashSet},
    path::Path,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{ready, Context, Poll},
};

use async_trait::async_trait;
use aws_sdk_s3::{
    config::{
        interceptors::BeforeTransmitInterceptorContextMut, BehaviorVersion, ConfigBag, Credentials, Intercept, Region,
        RequestChecksumCalculation, ResponseChecksumValidation, RuntimeComponents,
    },
    error::{BoxError, DisplayErrorContext, ProvideErrorMetadata, SdkError},
    operation::get_object::GetObjectOutput,
    presigning::PresigningConfig,
    primitives::{ByteStream as S3Body, SdkBody},
    types::{BucketLocationConstraint, BucketVersioningStatus, CompletedMultipartUpload, CompletedPart, CreateBucketConfiguration, Object, StorageClass},
    Client,
};
use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use http_body::{Frame, SizeHint};

use crate::{
    backends::upload::{guess_content_type, parallel, read_block_async, Gate, PIECE},
    speed::UPLOADS,
    storage::{
        check, content_range, is_busy, unless_cancelled, BlobEntry, BlobProperties, ByteStream, CancelToken, ContinueFrom, DetailRules, Details, DetailsChange, Download, ErrorKind,
        Features, FileVersion, LinkRequest, LinkRules, ListPage, ProgressFn, Result, SessionSlot, ShareLink, Storage, StorageError,
        TransferError, UploadSession,
    },
    time::now_ms,
};

pub const PART_SIZE: u64 = 8 * 1024 * 1024;
pub const PARALLEL_PARTS: usize = 4;
/// S3 allows at most this many parts in one multipart upload.
const MAX_PARTS: u64 = 10_000;
/// Largest object a single CopyObject request can copy.
const SINGLE_COPY_MAX: u64 = 5 * 1024 * 1024 * 1024;
/// Part size when a larger object is copied in pieces.
const COPY_PART_SIZE: u64 = 1024 * 1024 * 1024;
/// S3 returns at most this many keys per listing page.
const MAX_KEYS: u32 = 1000;
/// S3 accepts signatures for at most this long.
const LINK_MAX_DAYS: u32 = 7;
/// Id S3 gives an object stored while versioning was not on.
const NULL_VERSION: &str = "null";
pub const DEFAULT_REGION: &str = "us-east-1";

/// How to reach an S3 account.
#[derive(Clone)]
pub struct S3Config {
    pub access_key_id: String,
    pub secret_access_key: String,
    /// Region requests are signed for; for AWS, also where new buckets go.
    pub region: String,
    /// Endpoint of an S3-compatible service; `None` = Amazon S3.
    pub endpoint: Option<String>,
    /// Show only this bucket, for keys that are not allowed to list buckets.
    pub bucket: Option<String>,
}

impl std::fmt::Debug for S3Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Config")
            .field("region", &self.region)
            .field("endpoint", &self.endpoint)
            .field("bucket", &self.bucket)
            .finish_non_exhaustive() // never the keys
    }
}

pub struct S3Client {
    /// Client for the configured region (or the custom endpoint).
    home: Client,
    region: String,
    endpoint: Option<url::Url>,
    only_bucket: Option<String>,
    /// Clients for buckets found to live in another region, by bucket.
    by_bucket: Mutex<HashMap<String, Client>>,
}

impl S3Client {
    pub fn new(cfg: &S3Config) -> Result<Self> {
        let region = if cfg.region.trim().is_empty() { DEFAULT_REGION } else { cfg.region.trim() }.to_string();
        let endpoint = match cfg.endpoint.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
            Some(e) => Some(parse_endpoint(e)?),
            None => None,
        };
        let credentials = Credentials::new(cfg.access_key_id.trim(), cfg.secret_access_key.trim(), None, None, "account");
        let mut b = aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new(region.clone()))
            .credentials_provider(credentials)
            .interceptor(PaceUploads);
        if let Some(url) = &endpoint {
            // S3-compatible services: bucket in the path, and no checksum
            // trailers, which several of them reject.
            b = b
                .endpoint_url(url.as_str().trim_end_matches('/'))
                .force_path_style(true)
                .request_checksum_calculation(RequestChecksumCalculation::WhenRequired)
                .response_checksum_validation(ResponseChecksumValidation::WhenRequired);
        }
        Ok(Self {
            home: Client::from_conf(b.build()),
            region,
            endpoint,
            only_bucket: cfg.bucket.as_deref().map(str::trim).filter(|b| !b.is_empty()).map(str::to_owned),
            by_bucket: Mutex::new(HashMap::new()),
        })
    }

    /// The client that can address `bucket`: against AWS, one for the
    /// bucket's own region (asked once per bucket, then remembered).
    async fn client(&self, bucket: &str) -> Client {
        if self.endpoint.is_some() {
            return self.home.clone();
        }
        if let Some(c) = self.by_bucket.lock().expect("bucket clients lock").get(bucket) {
            return c.clone();
        }
        // The bucket's region comes back with the answer, and with the
        // "wrong region" refusal too.
        let found = match self.home.head_bucket().bucket(bucket).send().await {
            Ok(out) => out.bucket_region().map(str::to_owned),
            Err(e) => e.raw_response().and_then(|r| r.headers().get("x-amz-bucket-region")).map(str::to_owned),
        };
        let Some(bucket_region) = found else {
            return self.home.clone(); // unknown: let the real request report why
        };
        let client = if bucket_region == self.region {
            self.home.clone()
        } else {
            Client::from_conf(self.home.config().to_builder().region(Region::new(bucket_region)).build())
        };
        self.by_bucket.lock().expect("bucket clients lock").insert(bucket.to_string(), client.clone());
        client
    }

    /// Address of an object, for the Properties dialog.
    fn object_url(&self, bucket: &str, key: &str) -> String {
        let (mut url, in_path) = match &self.endpoint {
            Some(e) => (e.clone(), true),
            None => {
                let virtual_host = format!("https://{bucket}.s3.{}.amazonaws.com/", self.region);
                match url::Url::parse(&virtual_host) {
                    Ok(u) => (u, false),
                    // Bucket names that can't be a host name (rare, old).
                    Err(_) => (
                        url::Url::parse(&format!("https://s3.{}.amazonaws.com/", self.region)).expect("region host"),
                        true,
                    ),
                }
            }
        };
        if let Ok(mut segs) = url.path_segments_mut() {
            segs.pop_if_empty();
            if in_path {
                segs.push(bucket);
            }
            segs.extend(key.split('/'));
        }
        url.to_string()
    }

    async fn copy_single(&self, client: &Client, src: Source<'_>, dest_bucket: &str, to: &str) -> Result<()> {
        client
            .copy_object()
            .copy_source(src.header())
            .set_storage_class(src.class.cloned())
            .bucket(dest_bucket)
            .key(to)
            .send()
            .await
            .map_err(s3_error)?;
        Ok(())
    }

    /// Copy an object in `part_size` pieces whatever its size (tests).
    #[doc(hidden)]
    pub async fn copy_with_part_size(&self, src_bucket: &str, from: &str, dest_bucket: &str, to: &str, part_size: u64) -> Result<()> {
        let size = self.properties(src_bucket, from).await?.size.unwrap_or(0);
        let client = self.client(dest_bucket).await;
        let src = Source { bucket: src_bucket, key: from, version: None, class: None };
        self.copy_in_parts(&client, src, dest_bucket, to, size, part_size).await
    }

    /// Copy an object, or an earlier version of one, whatever its size.
    async fn copy_any(&self, src: Source<'_>, dest_bucket: &str, to: &str) -> Result<()> {
        let client = self.client(dest_bucket).await;
        let Err(first) = self.copy_single(&client, src, dest_bucket, to).await else {
            return Ok(());
        };
        // One request copies up to 5 GiB; a larger object goes in parts.
        // Asked only after a failure, so ordinary copies stay one request.
        let from = self.client(src.bucket).await;
        let head = from.head_object().bucket(src.bucket).key(src.key).set_version_id(src.version.map(str::to_owned));
        let size = match head.send().await {
            Ok(h) => h.content_length().and_then(|n| u64::try_from(n).ok()).unwrap_or(0),
            Err(_) => return Err(first),
        };
        if size <= SINGLE_COPY_MAX {
            return Err(first);
        }
        self.copy_in_parts(&client, src, dest_bucket, to, size, COPY_PART_SIZE).await
    }

    /// Copy an object of `size` bytes in `part_size` pieces (for objects too
    /// large for one CopyObject request).
    async fn copy_in_parts(
        &self,
        client: &Client,
        src: Source<'_>,
        dest_bucket: &str,
        to: &str,
        size: u64,
        part_size: u64,
    ) -> Result<()> {
        let from = self.client(src.bucket).await;
        let head = from.head_object().bucket(src.bucket).key(src.key).set_version_id(src.version.map(str::to_owned));
        let head = head.send().await.map_err(s3_error)?;
        let started = client
            .create_multipart_upload()
            .bucket(dest_bucket)
            .key(to)
            .set_content_type(head.content_type().map(str::to_owned))
            .set_metadata(head.metadata().cloned())
            .set_storage_class(src.class.cloned())
            .send()
            .await
            .map_err(s3_error)?;
        let upload_id = started.upload_id().ok_or_else(|| StorageError::other("S3 did not return an upload id"))?.to_string();

        let result = async {
            let mut parts = Vec::new();
            let count = size.div_ceil(part_size);
            for i in 0..count {
                let first = i * part_size;
                let last = (first + part_size).min(size) - 1;
                let number = (i + 1) as i32;
                let out = client
                    .upload_part_copy()
                    .bucket(dest_bucket)
                    .key(to)
                    .upload_id(&upload_id)
                    .part_number(number)
                    .copy_source(src.header())
                    .copy_source_range(format!("bytes={first}-{last}"))
                    .send()
                    .await
                    .map_err(s3_error)?;
                let etag = out.copy_part_result().and_then(|r| r.e_tag()).map(str::to_owned);
                parts.push(CompletedPart::builder().part_number(number).set_e_tag(etag).build());
            }
            complete(client, dest_bucket, to, &upload_id, parts).await
        }
        .await;
        if result.is_err() {
            abort(client, dest_bucket, to, &upload_id).await;
        }
        result
    }
}

fn parse_endpoint(text: &str) -> Result<url::Url> {
    let with_scheme = if text.contains("://") { text.to_string() } else { format!("https://{text}") };
    let url = url::Url::parse(&with_scheme)
        .map_err(|e| StorageError::other(format!("endpoint is not a valid address: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(StorageError::other("endpoint must be an http or https address"));
    }
    Ok(url)
}

/// Host of the endpoint as shown next to an account, or `None` if it isn't
/// a usable address.
pub fn endpoint_host(text: &str) -> Option<String> {
    parse_endpoint(text.trim()).ok().and_then(|u| u.host_str().map(str::to_owned))
}

/// An object to copy; `version`: as it was then.
#[derive(Clone, Copy)]
struct Source<'a> {
    bucket: &'a str,
    key: &'a str,
    version: Option<&'a str>,
    /// Storage class for the copy; `None` = the default one.
    class: Option<&'a StorageClass>,
}

impl Source<'_> {
    fn header(&self) -> String {
        let object = copy_source(self.bucket, self.key);
        match self.version {
            Some(v) => format!("{object}?versionId={v}"),
            None => object,
        }
    }
}

fn body_stream(out: GetObjectOutput) -> ByteStream {
    let chunks = futures::stream::try_unfold(out.body, |mut body| async move {
        match body.try_next().await {
            Ok(Some(chunk)) => Ok(Some((chunk, body))),
            Ok(None) => Ok(None),
            Err(e) => Err(StorageError::new(ErrorKind::Interrupted, format!("download interrupted: {e}")).with_source(e)),
        }
    });
    chunks.boxed()
}

/// `bucket/key`, percent-encoded as the copy-source header requires.
fn copy_source(bucket: &str, key: &str) -> String {
    let mut out = String::with_capacity(bucket.len() + key.len() + 1);
    for b in bucket.bytes().chain(std::iter::once(b'/')).chain(key.bytes()) {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Keeps the service's own code and message; a missing bucket or object is
/// [`ErrorKind::NotFound`]. Never [`ErrorKind::Auth`]: there is no sign-in
/// to send the user to, so a refused key reads as what S3 said about it.
fn s3_error<E>(e: SdkError<E>) -> StorageError
where
    E: ProvideErrorMetadata + std::error::Error + Send + Sync + 'static,
{
    let status = e.raw_response().map(|r| r.status().as_u16());
    let not_found = status == Some(404) || matches!(e.code(), Some("NoSuchKey" | "NoSuchBucket" | "NoSuchUpload" | "NotFound"));
    let interrupted = matches!(e, SdkError::DispatchFailure(_) | SdkError::TimeoutError(_) | SdkError::ResponseError(_))
        || status.is_some_and(is_busy);
    let message = match (e.code(), e.message(), status) {
        (Some(code), Some(msg), _) => format!("{msg} ({code})"),
        (Some(code), None, _) => code.to_string(),
        // HEAD requests carry no error body.
        (None, _, Some(403)) => "access denied (HTTP 403)".to_string(),
        (None, _, Some(s)) if matches!(e, SdkError::ServiceError(_)) => format!("the request failed (HTTP {s})"),
        _ => DisplayErrorContext(&e).to_string(),
    };
    let kind = if not_found {
        ErrorKind::NotFound
    } else if status == Some(412) {
        ErrorKind::Changed
    } else if interrupted {
        ErrorKind::Interrupted
    } else {
        ErrorKind::Other
    };
    StorageError::new(kind, message).with_source(e)
}

fn entry(o: &Object) -> Option<BlobEntry> {
    Some(BlobEntry {
        name: o.key()?.to_string(),
        size: o.size().and_then(|s| u64::try_from(s).ok()).unwrap_or(0),
        last_modified_ms: o.last_modified().and_then(|t| t.to_millis().ok()),
        content_type: None, // not part of an S3 listing
        access_tier: o.storage_class().map(|c| c.as_str().to_string()),
        deleted: false,
        remaining_retention_days: None,
        is_directory: false,
    })
}

async fn complete(client: &Client, bucket: &str, key: &str, upload_id: &str, mut parts: Vec<CompletedPart>) -> Result<()> {
    parts.sort_by_key(|p| p.part_number());
    client
        .complete_multipart_upload()
        .bucket(bucket)
        .key(key)
        .upload_id(upload_id)
        .multipart_upload(CompletedMultipartUpload::builder().set_parts(Some(parts)).build())
        .send()
        .await
        .map_err(s3_error)?;
    Ok(())
}

/// The parts of an upload S3 already has, with the size this app would give
/// them; `None` when S3 no longer knows the upload.
async fn parts_present(
    client: &Client,
    bucket: &str,
    key: &str,
    upload_id: &str,
    len_of: impl Fn(usize) -> u64,
) -> Result<Option<Vec<CompletedPart>>> {
    let mut parts = Vec::new();
    let mut marker: Option<String> = None;
    loop {
        let page = match client.list_parts().bucket(bucket).key(key).upload_id(upload_id).set_part_number_marker(marker).send().await {
            Ok(p) => p,
            Err(e) => {
                let e = s3_error(e);
                return if e.kind() == ErrorKind::NotFound { Ok(None) } else { Err(e) };
            }
        };
        for p in page.parts() {
            let Some(number) = p.part_number().filter(|n| *n >= 1) else { continue };
            if p.size().and_then(|s| u64::try_from(s).ok()) == Some(len_of(number as usize - 1)) {
                parts.push(CompletedPart::builder().part_number(number).set_e_tag(p.e_tag().map(str::to_owned)).build());
            }
        }
        marker = page.next_part_number_marker().map(str::to_owned);
        if page.is_truncated() != Some(true) || marker.is_none() {
            return Ok(Some(parts));
        }
    }
}

/// Best effort: unfinished parts are otherwise stored (and billed) for ever.
async fn abort(client: &Client, bucket: &str, key: &str, upload_id: &str) {
    let _ = client.abort_multipart_upload().bucket(bucket).key(key).upload_id(upload_id).send().await;
}

/// Makes request bodies keep to the user's speed limit. Works on what goes
/// over the wire, after signing and checksums.
#[derive(Debug)]
struct PaceUploads;

impl Intercept for PaceUploads {
    fn name(&self) -> &'static str {
        "PaceUploads"
    }

    fn modify_before_transmit(
        &self,
        context: &mut BeforeTransmitInterceptorContextMut<'_>,
        _: &RuntimeComponents,
        _: &mut ConfigBag,
    ) -> std::result::Result<(), BoxError> {
        let body = context.request_mut().body_mut();
        if UPLOADS.is_set() && body.content_length().is_none_or(|n| n > PIECE as u64) {
            let whole = std::mem::replace(body, SdkBody::taken());
            *body = whole.map_preserve_contents(|inner| {
                SdkBody::from_body_1_x(PacedS3Body { inner, held: Bytes::new(), gate: Gate::default() })
            });
        }
        Ok(())
    }
}

struct PacedS3Body {
    inner: SdkBody,
    /// Read from `inner`, not passed on yet.
    held: Bytes,
    gate: Gate,
}

impl http_body::Body for PacedS3Body {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<std::result::Result<Frame<Bytes>, BoxError>>> {
        let this = &mut *self;
        while this.held.is_empty() {
            match ready!(Pin::new(&mut this.inner).poll_frame(cx)) {
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(data) => this.held = data,
                    Err(trailers) => return Poll::Ready(Some(Ok(trailers))),
                },
                other => return Poll::Ready(other),
            }
        }
        let n = this.held.len().min(PIECE);
        ready!(this.gate.poll_pass(cx, n));
        Poll::Ready(Some(Ok(Frame::data(this.held.split_to(n)))))
    }

    fn is_end_stream(&self) -> bool {
        self.held.is_empty() && http_body::Body::is_end_stream(&self.inner)
    }

    fn size_hint(&self) -> SizeHint {
        let inner = http_body::Body::size_hint(&self.inner);
        let held = self.held.len() as u64;
        let mut hint = SizeHint::new();
        hint.set_lower(inner.lower() + held);
        if let Some(upper) = inner.upper() {
            hint.set_upper(upper + held);
        }
        hint
    }
}

/// Part size for a file: `PART_SIZE`, or larger for files that would
/// otherwise need more than `MAX_PARTS` parts.
fn part_size_for(size: u64) -> u64 {
    PART_SIZE.max(size.div_ceil(MAX_PARTS))
}

/// S3 bucket naming rules (general-purpose buckets).
pub fn validate_bucket_name(name: &str) -> std::result::Result<(), String> {
    let ok_len = (3..=63).contains(&name.len());
    let ok_chars = name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.');
    let ok_ends = name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().last().is_some_and(|c| c.is_ascii_alphanumeric());
    if ok_len && ok_chars && ok_ends && !name.contains("..") {
        Ok(())
    } else {
        Err("bucket names are 3-63 characters: lowercase letters, digits, hyphens and single dots, starting and ending with a letter or digit".into())
    }
}

#[async_trait]
impl Storage for S3Client {
    async fn list_roots(&self) -> Result<Vec<String>> {
        if let Some(bucket) = &self.only_bucket {
            // Prove the key can read it, as listing buckets would.
            self.list_folder(bucket, "", None, 1, false).await?;
            return Ok(vec![bucket.clone()]);
        }
        let mut names = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let out = self.home.list_buckets().set_continuation_token(token).send().await.map_err(s3_error)?;
            names.extend(out.buckets().iter().filter_map(|b| b.name().map(str::to_owned)));
            token = out.continuation_token().map(str::to_owned);
            if token.is_none() {
                names.sort();
                return Ok(names);
            }
        }
    }

    async fn create_root(&self, name: &str) -> Result<()> {
        let mut req = self.home.create_bucket().bucket(name);
        // AWS wants the region spelled out, except for its default one.
        if self.endpoint.is_none() && self.region != DEFAULT_REGION {
            let place = BucketLocationConstraint::from(self.region.as_str());
            req = req.create_bucket_configuration(CreateBucketConfiguration::builder().location_constraint(place).build());
        }
        req.send().await.map_err(s3_error)?;
        Ok(())
    }

    async fn delete_root(&self, name: &str) -> Result<()> {
        self.client(name).await.delete_bucket().bucket(name).send().await.map_err(s3_error)?;
        self.by_bucket.lock().expect("bucket clients lock").remove(name);
        Ok(())
    }

    async fn list_folder(
        &self,
        container: &str,
        prefix: &str,
        marker: Option<&str>,
        max_results: u32,
        _include_deleted: bool,
    ) -> Result<ListPage> {
        let out = self
            .client(container)
            .await
            .list_objects_v2()
            .bucket(container)
            .delimiter("/")
            .max_keys(max_results.clamp(1, MAX_KEYS) as i32)
            .set_prefix((!prefix.is_empty()).then(|| prefix.to_string()))
            .set_continuation_token(marker.filter(|m| !m.is_empty()).map(str::to_owned))
            .send()
            .await
            .map_err(s3_error)?;
        Ok(ListPage {
            folders: out.common_prefixes().iter().filter_map(|p| p.prefix().map(str::to_owned)).collect(),
            // The folder's own zero-byte marker ("photos/") is not a file in it.
            blobs: out.contents().iter().filter_map(entry).filter(|b| b.name != prefix).collect(),
            next_marker: out.next_continuation_token().filter(|_| out.is_truncated() == Some(true)).map(str::to_owned),
        })
    }

    async fn list_flat_page(
        &self,
        container: &str,
        prefix: &str,
        _include_deleted: bool,
        marker: Option<&str>,
        max_results: Option<u32>,
    ) -> Result<ListPage> {
        let out = self
            .client(container)
            .await
            .list_objects_v2()
            .bucket(container)
            .max_keys(max_results.unwrap_or(MAX_KEYS).clamp(1, MAX_KEYS) as i32)
            .set_prefix((!prefix.is_empty()).then(|| prefix.to_string()))
            .set_continuation_token(marker.filter(|m| !m.is_empty()).map(str::to_owned))
            .send()
            .await
            .map_err(s3_error)?;
        Ok(ListPage {
            folders: Vec::new(),
            blobs: out.contents().iter().filter_map(entry).collect(),
            next_marker: out.next_continuation_token().filter(|_| out.is_truncated() == Some(true)).map(str::to_owned),
        })
    }

    async fn exists(&self, container: &str, name: &str) -> Result<bool> {
        match self.client(container).await.head_object().bucket(container).key(name).send().await {
            Ok(_) => Ok(true),
            Err(e) => match s3_error(e) {
                e if e.kind() == ErrorKind::NotFound => Ok(false),
                e => Err(e),
            },
        }
    }

    async fn properties(&self, container: &str, name: &str) -> Result<BlobProperties> {
        let h = self.client(container).await.head_object().bucket(container).key(name).send().await.map_err(s3_error)?;
        Ok(BlobProperties {
            name: name.to_string(),
            url: self.object_url(container, name),
            size: h.content_length().and_then(|n| u64::try_from(n).ok()),
            content_type: h.content_type().map(str::to_owned),
            content_encoding: h.content_encoding().map(str::to_owned),
            content_language: h.content_language().map(str::to_owned),
            content_disposition: h.content_disposition().map(str::to_owned),
            cache_control: h.cache_control().map(str::to_owned),
            content_md5: None,
            etag: h.e_tag().map(str::to_owned),
            created_ms: None,
            last_modified_ms: h.last_modified().and_then(|t| t.to_millis().ok()),
            blob_type: None,
            // S3 leaves the class out for its default one.
            access_tier: Some(h.storage_class().map_or("STANDARD", |c| c.as_str()).to_string()),
            access_tier_inferred: None,
            archive_status: None,
            lease_state: None,
            lease_status: None,
            server_encrypted: Some(h.server_side_encryption().is_some()),
            version_id: h.version_id().map(str::to_owned),
            metadata: h.metadata().map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default(),
        })
    }

    async fn delete(&self, container: &str, name: &str) -> Result<()> {
        self.client(container).await.delete_object().bucket(container).key(name).send().await.map_err(s3_error)?;
        Ok(())
    }

    async fn copy(&self, src_container: &str, from: &str, dest_container: &str, to: &str) -> Result<()> {
        self.copy_any(Source { bucket: src_container, key: from, version: None, class: None }, dest_container, to).await
    }

    fn features(&self) -> Features {
        Features {
            share_links: Some(LinkRules {
                max_days: Some(LINK_MAX_DAYS),
                folders: false,
                organization: false,
                cancel_hint: "To end it sooner, move or delete the file, or deactivate this account's access key.".into(),
            }),
            versions: true,
            details: Some(DetailRules {
                metadata_words: false,
                hint: "S3 can only change these, tags aside, by writing the file again. Its date changes, and a bucket with versioning keeps the file as it was.",
            }),
            ..Features::default()
        }
    }

    async fn share_link(&self, container: &str, name: &str, request: &LinkRequest) -> Result<ShareLink> {
        let expires = PresigningConfig::expires_in(request.lifetime).map_err(|e| StorageError::other(e.to_string()))?;
        let expires_ms = now_ms() + i64::try_from(request.lifetime.as_millis()).unwrap_or(i64::MAX / 2);
        // A browser sends no checksum headers, so none may be part of the signature.
        let plain = aws_sdk_s3::Config::builder().response_checksum_validation(ResponseChecksumValidation::WhenRequired);
        let signed = self
            .client(container)
            .await
            .get_object()
            .bucket(container)
            .key(name)
            .customize()
            .config_override(plain)
            .presigned(expires)
            .await
            .map_err(s3_error)?;
        Ok(ShareLink { url: signed.uri().to_string(), expires_ms: Some(expires_ms) })
    }

    async fn details(&self, container: &str, name: &str) -> Result<Details> {
        details::read(&self.client(container).await, container, name).await
    }

    async fn set_details(&self, container: &str, name: &str, change: &DetailsChange) -> Result<()> {
        details::change(&self.client(container).await, container, name, change).await
    }

    async fn list_versions(&self, container: &str, name: &str) -> Result<Vec<FileVersion>> {
        let client = self.client(container).await;
        let mut found: Vec<FileVersion> = Vec::new();
        let (mut key, mut version): (Option<String>, Option<String>) = (None, None);
        loop {
            let out = client
                .list_object_versions()
                .bucket(container)
                .prefix(name)
                .set_key_marker(key)
                .set_version_id_marker(version)
                .send()
                .await
                .map_err(s3_error)?;
            // Newest first, as S3 lists them. Names come in order, and `name`
            // itself before the longer ones it is a prefix of.
            found.extend(out.versions().iter().filter(|v| v.key() == Some(name)).map(|v| FileVersion {
                id: v.version_id().unwrap_or(NULL_VERSION).to_string(),
                current: v.is_latest() == Some(true),
                snapshot: false,
                last_modified_ms: v.last_modified().and_then(|t| t.to_millis().ok()),
                size: v.size().and_then(|s| u64::try_from(s).ok()),
                access_tier: v.storage_class().map(|c| c.as_str().to_string()),
                modified_by: None,
            }));
            key = out.next_key_marker().map(str::to_owned);
            version = out.next_version_id_marker().map(str::to_owned);
            if out.is_truncated() != Some(true) || key.as_deref() != Some(name) {
                return Ok(found);
            }
        }
    }

    async fn restore_version(&self, container: &str, name: &str, version: &str) -> Result<()> {
        let client = self.client(container).await;
        let head = client.head_object().bucket(container).key(name).send().await.map_err(s3_error)?;
        // An object without a version of its own is overwritten for good,
        // unless versioning is on by now.
        if head.version_id().is_none_or(|v| v == NULL_VERSION) {
            let state = client.get_bucket_versioning().bucket(container).send().await.map_err(s3_error)?;
            if state.status() != Some(&BucketVersioningStatus::Enabled) {
                return Err(StorageError::other(
                    "versioning is turned off for this bucket, so restoring would lose the current contents. \
                     Save a copy of the earlier version instead",
                ));
            }
        }
        // A copy goes to the default storage class unless told otherwise.
        let old = client.head_object().bucket(container).key(name).version_id(version).send().await.map_err(s3_error)?;
        let class = match old.storage_class() {
            None => Some(&StorageClass::Standard), // S3 leaves its default one out
            // An archived version, readable for now: don't archive the copy.
            Some(StorageClass::Glacier | StorageClass::DeepArchive) => None,
            kept => kept,
        };
        self.copy_any(Source { bucket: container, key: name, version: Some(version), class }, container, name).await
    }

    async fn download_version(&self, container: &str, name: &str, version: &str) -> Result<ByteStream> {
        let request = self.client(container).await.get_object().bucket(container).key(name).version_id(version);
        Ok(body_stream(request.send().await.map_err(s3_error)?))
    }

    async fn create_empty_file(&self, container: &str, name: &str) -> Result<()> {
        self.client(container)
            .await
            .put_object()
            .bucket(container)
            .key(name)
            .body(S3Body::from_static(b""))
            .send()
            .await
            .map_err(s3_error)?;
        Ok(())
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
        let content_type = guess_content_type(path);
        let client = self.client(container).await;

        if size <= PART_SIZE {
            let data = read_block_async(path.to_path_buf(), 0, size as usize).await?;
            check(cancel)?;
            let put = client.put_object().bucket(container).key(name).content_type(content_type).body(S3Body::from(data));
            unless_cancelled(cancel, async { put.send().await.map_err(s3_error) }).await?;
            progress(size);
            return Ok(size);
        }

        let part_size = part_size_for(size);
        let count = size.div_ceil(part_size) as usize;
        let len_of = |i: usize| size.saturating_sub(i as u64 * part_size).min(part_size);

        let known = match session.get() {
            Some(s) => parts_present(&client, container, name, &s.id, len_of).await?.map(|parts| (s.id, parts)),
            None => None,
        };
        let (upload_id, mut parts) = match known {
            Some(k) => k,
            None => {
                let started = client
                    .create_multipart_upload()
                    .bucket(container)
                    .key(name)
                    .content_type(content_type)
                    .send()
                    .await
                    .map_err(s3_error)?;
                let id = started.upload_id().ok_or_else(|| StorageError::other("S3 did not return an upload id"))?.to_string();
                session.set(Some(UploadSession { id: id.clone(), secret: false }));
                (id, Vec::new())
            }
        };
        let present: HashSet<usize> = parts.iter().filter_map(|p| Some(p.part_number()? as usize - 1)).collect();
        if !present.is_empty() {
            progress(present.iter().map(|&i| len_of(i)).sum());
        }

        let send_part = |i: usize| {
            let (client, upload_id, progress) = (&client, &upload_id, progress.clone());
            let path = path.to_path_buf();
            async move {
                check(cancel)?;
                let len = len_of(i);
                let data = read_block_async(path, i as u64 * part_size, len as usize).await?;
                check(cancel)?;
                let number = (i + 1) as i32;
                let put = client
                    .upload_part()
                    .bucket(container)
                    .key(name)
                    .upload_id(upload_id)
                    .part_number(number)
                    .body(S3Body::from(data));
                let out = unless_cancelled(cancel, async { put.send().await.map_err(s3_error) }).await?;
                progress(len);
                let part = CompletedPart::builder().part_number(number).set_e_tag(out.e_tag().map(str::to_owned)).build();
                Ok::<_, TransferError>(part)
            }
        };
        let missing = (0..count).filter(|i| !present.contains(i));
        let sent: Vec<CompletedPart> =
            futures::stream::iter(missing).map(send_part).buffer_unordered(parallel(PARALLEL_PARTS)).try_collect().await?;
        parts.extend(sent);
        check(cancel)?;
        complete(&client, container, name, &upload_id, parts).await?;
        Ok(size)
    }

    async fn discard_upload(&self, container: &str, name: &str, session: &UploadSession) {
        abort(&self.client(container).await, container, name, &session.id).await;
    }

    async fn download_from(&self, container: &str, name: &str, from: Option<&ContinueFrom>) -> Result<Download> {
        let out = self
            .client(container)
            .await
            .get_object()
            .bucket(container)
            .key(name)
            .set_range(from.map(|f| format!("bytes={}-", f.offset)))
            .set_if_match(from.map(|f| f.etag.clone()))
            .send()
            .await
            .map_err(s3_error)?;
        let range = out.content_range().and_then(content_range);
        Ok(Download {
            start: range.map_or(0, |(start, _)| start),
            size: range.map(|(_, total)| total).or(out.content_length().and_then(|n| u64::try_from(n).ok())),
            etag: out.e_tag().map(str::to_owned),
            body: body_stream(out),
        })
    }
}

/// Client for an S3 account, ready for the app's account cache.
pub fn client_from_config(cfg: &S3Config) -> Result<Arc<dyn Storage>> {
    Ok(Arc::new(S3Client::new(cfg)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the SDK sends to AWS: data, then a checksum as a trailer.
    struct WithTrailer(Vec<Frame<Bytes>>);

    impl http_body::Body for WithTrailer {
        type Data = Bytes;
        type Error = BoxError;
        fn poll_frame(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<std::result::Result<Frame<Bytes>, BoxError>>> {
            Poll::Ready(self.0.pop().map(Ok))
        }
        fn size_hint(&self) -> SizeHint {
            SizeHint::with_exact(self.0.iter().filter_map(|f| f.data_ref()).map(|d| d.len() as u64).sum())
        }
    }

    #[tokio::test]
    async fn a_paced_body_keeps_its_length_and_trailer() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("x-amz-checksum-crc32", "abcd".parse().unwrap());
        let frames = vec![Frame::trailers(headers.clone()), Frame::data(Bytes::from(vec![2; 10])), Frame::data(Bytes::from(vec![1; PIECE + 1]))];
        let inner = SdkBody::from_body_1_x(WithTrailer(frames));
        let mut paced = Box::pin(PacedS3Body { inner, held: Bytes::new(), gate: Gate::default() });
        let (mut sizes, mut trailer) = (Vec::new(), None);
        loop {
            let left = http_body::Body::size_hint(&*paced).exact();
            match std::future::poll_fn(|cx| http_body::Body::poll_frame(paced.as_mut(), cx)).await {
                Some(frame) => match frame.unwrap().into_data() {
                    Ok(d) => sizes.push((left, d.len())),
                    Err(f) => trailer = f.into_trailers().ok(),
                },
                None => break,
            }
        }
        let all = PIECE as u64 + 11;
        assert_eq!(sizes, [(Some(all), PIECE), (Some(11), 1), (Some(10), 10)]);
        assert_eq!(trailer, Some(headers));
    }

    fn client(endpoint: Option<&str>) -> S3Client {
        S3Client::new(&S3Config {
            access_key_id: "AKIAEXAMPLE".into(),
            secret_access_key: "secret".into(),
            region: "eu-west-2".into(),
            endpoint: endpoint.map(str::to_owned),
            bucket: None,
        })
        .unwrap()
    }

    #[test]
    fn copy_source_is_percent_encoded() {
        assert_eq!(copy_source("my-bucket", "dir one/a+b#c.txt"), "my-bucket/dir%20one/a%2Bb%23c.txt");
        assert_eq!(copy_source("b", "é.txt"), "b/%C3%A9.txt");
    }

    #[test]
    fn object_urls() {
        assert_eq!(
            client(None).object_url("photos", "2024/a b.jpg"),
            "https://photos.s3.eu-west-2.amazonaws.com/2024/a%20b.jpg"
        );
        assert_eq!(
            client(Some("http://127.0.0.1:9000")).object_url("photos", "2024/a.jpg"),
            "http://127.0.0.1:9000/photos/2024/a.jpg"
        );
    }

    #[test]
    fn endpoints() {
        assert_eq!(endpoint_host("minio.example.com:9000").as_deref(), Some("minio.example.com"));
        assert_eq!(endpoint_host(" https://abc.r2.cloudflarestorage.com/ ").as_deref(), Some("abc.r2.cloudflarestorage.com"));
        assert!(parse_endpoint("ftp://x").is_err());
        assert!(parse_endpoint("http://").is_err());
    }

    #[test]
    fn part_sizes_stay_within_the_part_limit() {
        assert_eq!(part_size_for(9 * 1024 * 1024), PART_SIZE);
        let huge = 200 * 1024 * 1024 * 1024u64; // 200 GiB
        let part = part_size_for(huge);
        assert!(part > PART_SIZE);
        assert!(huge.div_ceil(part) <= MAX_PARTS);
    }

    #[test]
    fn bucket_names() {
        for ok in ["abc", "my-bucket-1", "logs.example.com"] {
            assert!(validate_bucket_name(ok).is_ok(), "{ok}");
        }
        for bad in ["ab", "Abc", "-abc", "abc-", "a..b", "a_b", &"a".repeat(64)] {
            assert!(validate_bucket_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn debug_never_shows_the_keys() {
        let cfg = S3Config {
            access_key_id: "AKIAEXAMPLE".into(),
            secret_access_key: "hunter2".into(),
            region: "us-east-1".into(),
            endpoint: None,
            bucket: None,
        };
        let text = format!("{cfg:?}");
        assert!(!text.contains("AKIAEXAMPLE") && !text.contains("hunter2"), "{text}");
    }
}
