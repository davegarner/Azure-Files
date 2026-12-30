//! Integration tests against an S3-compatible server. Ignored by default.
//!
//! ```sh
//! uvx --from 'moto[server]' moto_server -H 127.0.0.1 -p 5566 &
//! cargo test -p azure-blob-core --test s3 -- --ignored --test-threads=1
//! ```
//! `S3_TEST_ENDPOINT` points the tests at another server (e.g. MinIO, with
//! `S3_TEST_KEY` / `S3_TEST_SECRET`).

mod common;

use std::{
    collections::HashSet,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

use azure_blob_core::{
    accounts::new_account_id,
    listing::{existing_names_with, folder_stats},
    ops::{self, BulkAction, PasteMode},
    backends::s3::{S3Client, S3Config},
    storage::{CancelToken, ContinueFrom, FileVersion, LinkRequest, SessionSlot, TransferError, UploadSession},
    transfers::{download_blob, download_version, resume_download, resume_upload, Checkpoint, Progress, ReportFn},
    compare::{Folder, Kind},
    sync::{plan, Direction},
    usage::usage,
    ErrorKind, Storage,
};

use common::FlakyProxy;

fn config() -> S3Config {
    let var = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_string());
    S3Config {
        access_key_id: var("S3_TEST_KEY", "testing"),
        secret_access_key: var("S3_TEST_SECRET", "testing"),
        region: "us-east-1".into(),
        endpoint: Some(var("S3_TEST_ENDPOINT", "http://127.0.0.1:5566")),
        bucket: None,
    }
}

fn client() -> S3Client {
    S3Client::new(&config()).unwrap()
}

fn through(proxy: &FlakyProxy) -> S3Client {
    S3Client::new(&S3Config { endpoint: Some(format!("http://127.0.0.1:{}", proxy.port)), ..config() }).unwrap()
}

async fn fresh_bucket(c: &S3Client) -> String {
    let name = format!("t{}", new_account_id());
    c.create_root(&name).await.expect("create bucket (is the S3 test server running?)");
    name
}

/// Buckets must be empty before S3 deletes them.
async fn remove_bucket(c: &S3Client, bucket: &str) {
    let all = ops::expand_targets(c, bucket, &[], &["".into()], false).await.unwrap();
    assert!(ops::bulk(c, bucket, all, BulkAction::Delete).await.failed.is_empty());
    c.delete_root(bucket).await.unwrap();
}

async fn put(c: &S3Client, bucket: &str, name: &str, data: &[u8]) {
    let dir = std::env::temp_dir().join(format!("abc-s3-{}", new_account_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("f.txt");
    std::fs::write(&path, data).unwrap();
    c.upload_file(bucket, name, &path, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

async fn get(c: &S3Client, bucket: &str, name: &str) -> Vec<u8> {
    let dest = std::env::temp_dir().join(format!("abc-s3-dl-{}", new_account_id()));
    download_blob(c, bucket, name, &dest, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    let data = std::fs::read(&dest).unwrap();
    let _ = std::fs::remove_file(dest);
    data
}

async fn names(c: &S3Client, bucket: &str, prefix: &str) -> (Vec<String>, Vec<String>) {
    let p = c.list_folder(bucket, prefix, None, 1000, false).await.unwrap();
    (p.folders, p.blobs.into_iter().map(|b| b.name).collect())
}

#[tokio::test]
#[ignore = "needs an S3 test server"]
async fn bucket_lifecycle_and_single_bucket_accounts() {
    let c = client();
    let name = fresh_bucket(&c).await;
    assert!(c.list_roots().await.unwrap().contains(&name));

    // An account limited to one bucket shows just that bucket, and fails
    // to connect if the bucket isn't there.
    let only = S3Client::new(&S3Config { bucket: Some(name.clone()), ..config() }).unwrap();
    assert_eq!(only.list_roots().await.unwrap(), vec![name.clone()]);
    let missing = S3Client::new(&S3Config { bucket: Some(format!("{name}-nope")), ..config() }).unwrap();
    assert_eq!(missing.list_roots().await.unwrap_err().kind(), ErrorKind::NotFound);

    c.delete_root(&name).await.unwrap();
    assert!(!c.list_roots().await.unwrap().contains(&name));
}

#[tokio::test]
#[ignore = "needs an S3 test server"]
async fn upload_download_roundtrip_small_and_multipart() {
    let c = client();
    let bucket = fresh_bucket(&c).await;
    for size in [0usize, 5, 2 * 8 * 1024 * 1024 + 7] {
        let mut data = vec![0u8; size];
        getrandom::fill(&mut data).unwrap();
        put(&c, &bucket, "dir/blob one.txt", &data).await;
        assert!(get(&c, &bucket, "dir/blob one.txt").await == data, "size {size}");
        let p = c.properties(&bucket, "dir/blob one.txt").await.unwrap();
        assert_eq!((p.size, p.content_type.as_deref()), (Some(size as u64), Some("text/plain")), "size {size}");
        assert!(p.last_modified_ms.is_some());
        assert!(p.url.ends_with(&format!("/{bucket}/dir/blob%20one.txt")), "{}", p.url);
    }
    assert!(c.exists(&bucket, "dir/blob one.txt").await.unwrap());
    assert!(!c.exists(&bucket, "dir/nothing").await.unwrap());
    assert_eq!(c.properties(&bucket, "dir/nothing").await.unwrap_err().kind(), ErrorKind::NotFound);
    remove_bucket(&c, &bucket).await;
}

#[tokio::test]
#[ignore = "needs an S3 test server"]
async fn cancelled_upload_stops() {
    let c = client();
    let bucket = fresh_bucket(&c).await;
    let dir = std::env::temp_dir().join(format!("abc-s3-{}", new_account_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("big.bin");
    std::fs::write(&path, vec![7u8; 3 * 8 * 1024 * 1024]).unwrap();
    let cancel = CancelToken::new();
    let on_progress = cancel.clone();
    let r = c.upload_file(&bucket, "big.bin", &path, Arc::new(move |_| on_progress.cancel()), &cancel).await;
    assert!(matches!(r, Err(azure_blob_core::storage::TransferError::Cancelled)), "{r:?}");
    assert!(!c.exists(&bucket, "big.bin").await.unwrap(), "a cancelled upload leaves no object");
    let _ = std::fs::remove_dir_all(dir);
    remove_bucket(&c, &bucket).await;
}

#[tokio::test]
#[ignore = "needs an S3 test server"]
async fn folders_rename_paste_and_delete() {
    let c = client();
    let bucket = fresh_bucket(&c).await;
    put(&c, &bucket, "docs/a.txt", b"a").await;
    put(&c, &bucket, "docs/sub/b c.txt", b"b").await;
    put(&c, &bucket, "top.txt", b"t").await;

    // New folder placeholder.
    assert_eq!(ops::create_folder(&c, &bucket, "", "empty").await.unwrap(), "empty/");
    assert!(ops::create_folder(&c, &bucket, "", "empty").await.is_err(), "duplicate folder must fail");
    assert_eq!(names(&c, &bucket, "").await, (vec!["docs/".to_string(), "empty/".to_string()], vec!["top.txt".to_string()]));

    // Rename a file.
    let plan = ops::plan_rename(&c, &bucket, "top.txt", "renamed.txt").await.unwrap();
    assert!(!plan[0].exists);
    let r = ops::run_renames(&c, &bucket, plan).await;
    assert_eq!((r.succeeded, r.failed.len()), (1, 0));
    assert_eq!(names(&c, &bucket, "").await.1, vec!["renamed.txt"]);
    assert_eq!(get(&c, &bucket, "renamed.txt").await, b"t");

    // Rename a folder (recursive), then detect a conflict.
    let plan = ops::plan_rename(&c, &bucket, "docs/", "papers").await.unwrap();
    assert_eq!(plan.iter().map(|i| i.to.as_str()).collect::<Vec<_>>(), vec!["papers/a.txt", "papers/sub/b c.txt"]);
    assert_eq!(ops::run_renames(&c, &bucket, plan).await.succeeded, 2);
    assert_eq!(names(&c, &bucket, "").await.0, vec!["empty/", "papers/"]);
    assert_eq!(get(&c, &bucket, "papers/sub/b c.txt").await, b"b");
    put(&c, &bucket, "x.txt", b"x").await;
    assert!(ops::plan_rename(&c, &bucket, "x.txt", "renamed.txt").await.unwrap()[0].exists);

    // Copy a folder into another bucket, then duplicate a file in place.
    let other = fresh_bucket(&c).await;
    let plan = ops::plan_paste(&c, &bucket, &[], &["papers/".into()], &other, "in/", PasteMode::Copy).await.unwrap();
    let r = ops::run_paste(&c, &bucket, &other, plan, &["papers/".into()], PasteMode::Copy).await;
    assert_eq!((r.succeeded, r.failed.len()), (2, 0));
    assert_eq!(names(&c, &other, "in/papers/").await, (vec!["in/papers/sub/".to_string()], vec!["in/papers/a.txt".to_string()]));
    let plan = ops::plan_paste(&c, &bucket, &["x.txt".into()], &[], &bucket, "", PasteMode::Copy).await.unwrap();
    assert_eq!(plan[0].to, "x copy.txt");
    assert_eq!(ops::run_paste(&c, &bucket, &bucket, plan, &[], PasteMode::Copy).await.succeeded, 1);

    // Move a file between buckets.
    let plan = ops::plan_paste(&c, &bucket, &["x.txt".into()], &[], &other, "", PasteMode::Move).await.unwrap();
    assert_eq!(ops::run_paste(&c, &bucket, &other, plan, &[], PasteMode::Move).await.succeeded, 1);
    assert!(!c.exists(&bucket, "x.txt").await.unwrap() && c.exists(&other, "x.txt").await.unwrap());

    // Delete a folder.
    let r = ops::delete_selection(&c, &bucket, &[], &["papers/".into()]).await.unwrap();
    assert_eq!((r.succeeded, r.failed.len()), (2, 0));
    assert_eq!(names(&c, &bucket, "").await.0, vec!["empty/"]);

    // Deletes are final here, and the app is told so.
    let policy = c.delete_policy().await;
    assert!(policy.known && !policy.soft_delete_enabled && !policy.allow_permanent_delete);

    remove_bucket(&c, &bucket).await;
    remove_bucket(&c, &other).await;
}

/// Folder markers ("photos/" zero-byte objects, as the S3 console makes)
/// are folders: not listed as a file, not counted, and gone when the folder
/// is deleted.
#[tokio::test]
#[ignore = "needs an S3 test server"]
async fn console_style_folder_markers() {
    let c = client();
    let bucket = fresh_bucket(&c).await;
    c.create_empty_file(&bucket, "photos/").await.unwrap();
    put(&c, &bucket, "photos/a.txt", b"12345").await;

    assert_eq!(names(&c, &bucket, "").await, (vec!["photos/".to_string()], vec![]));
    assert_eq!(names(&c, &bucket, "photos/").await, (vec![], vec!["photos/a.txt".to_string()]));
    let stats = folder_stats(&c, &bucket, "photos/", 5).await.unwrap();
    assert_eq!((stats.files, stats.bytes), (1, 5));
    let u = usage(&c, &bucket, "", &|_| {}, &CancelToken::new()).await.unwrap();
    assert_eq!((u.total.files, u.total.bytes, u.folders.list[0].name.as_str()), (1, 5, "photos"));
    assert_eq!(u.tiers.list[0].name, "STANDARD");

    let r = ops::delete_selection(&c, &bucket, &[], &["photos/".into()]).await.unwrap();
    assert_eq!((r.succeeded, r.failed.len()), (2, 0));
    assert_eq!(names(&c, &bucket, "").await, (vec![], vec![]));
    c.delete_root(&bucket).await.unwrap();
}

#[tokio::test]
#[ignore = "needs an S3 test server"]
async fn listing_pages_and_existing_names() {
    let c = client();
    let bucket = fresh_bucket(&c).await;
    for i in 0..60 {
        put(&c, &bucket, &format!("dest/sub{}/f{i}.txt", i % 3), b"x").await;
    }
    // Paging: 7 at a time until the marker runs out.
    let mut seen = Vec::new();
    let mut marker: Option<String> = None;
    loop {
        let page = c.list_flat_page(&bucket, "dest/", false, marker.as_deref(), Some(7)).await.unwrap();
        assert!(page.blobs.len() <= 7);
        seen.extend(page.blobs.into_iter().map(|b| b.name));
        match page.next_marker {
            Some(m) => marker = Some(m),
            None => break,
        }
    }
    assert_eq!(seen.len(), 60);

    let mut asked: Vec<String> = (0..60).map(|i| format!("dest/sub{}/f{i}.txt", i % 3)).collect();
    asked.extend((0..60).map(|i| format!("dest/sub{}/new{i}.txt", i % 3)));
    let expected: HashSet<String> = asked[..60].iter().cloned().collect();
    assert_eq!(existing_names_with(&c, &bucket, &asked, 10, None).await.unwrap(), expected, "complete listing");
    assert_eq!(existing_names_with(&c, &bucket, &asked, 2, Some(7)).await.unwrap(), expected, "cut short, rest by HEAD");
    remove_bucket(&c, &bucket).await;
}

#[tokio::test]
#[ignore = "needs an S3 test server"]
async fn large_objects_copy_in_parts() {
    let c = client();
    let bucket = fresh_bucket(&c).await;
    let mut data = vec![0u8; 11 * 1024 * 1024 + 3];
    getrandom::fill(&mut data).unwrap();
    put(&c, &bucket, "big.txt", &data).await;
    c.copy_with_part_size(&bucket, "big.txt", &bucket, "copy of big.txt", 5 * 1024 * 1024).await.unwrap();
    assert!(get(&c, &bucket, "copy of big.txt").await == data);
    assert_eq!(c.properties(&bucket, "copy of big.txt").await.unwrap().content_type.as_deref(), Some("text/plain"));
    remove_bucket(&c, &bucket).await;
}

#[tokio::test]
#[ignore]
async fn share_link_reads_the_file() {
    let c = client();
    let bucket = fresh_bucket(&c).await;
    put(&c, &bucket, "dir one/é & #1+%.txt", b"shared").await;
    let link = |days: u64| LinkRequest { lifetime: Duration::from_secs(days * 86_400), organization: false };
    let made = ops::share_link(&c, &bucket, "dir one/é & #1+%.txt", &link(7)).await.unwrap();
    assert_eq!(reqwest::get(&made.url).await.unwrap().text().await.unwrap(), "shared");
    // A browser sends no other headers, so only the host may be signed.
    assert!(made.url.contains("X-Amz-SignedHeaders=host&"), "{}", made.url);
    assert!(!made.url.contains("checksum"), "{}", made.url);
    assert!(matches!(ops::share_link(&c, &bucket, "a", &link(8)).await, Err(ops::OpError::Invalid(_))));
    remove_bucket(&c, &bucket).await;
}

/// A plain SDK client, for what the app doesn't do.
fn sdk() -> aws_sdk_s3::Client {
    use aws_sdk_s3::config::*;
    let cfg = config();
    aws_sdk_s3::Client::from_conf(
        aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new(cfg.region))
            .credentials_provider(Credentials::new(cfg.access_key_id, cfg.secret_access_key, None, None, "test"))
            .endpoint_url(cfg.endpoint.unwrap())
            .force_path_style(true)
            .build(),
    )
}

async fn set_versioning(bucket: &str, status: aws_sdk_s3::types::BucketVersioningStatus) {
    let v = aws_sdk_s3::types::VersioningConfiguration::builder().status(status).build();
    sdk().put_bucket_versioning().bucket(bucket).versioning_configuration(v).send().await.unwrap();
}

#[tokio::test]
#[ignore]
async fn versions_are_listed_saved_and_restored() {
    use aws_sdk_s3::types::BucketVersioningStatus::Enabled;
    let c = client();
    let bucket = fresh_bucket(&c).await;
    put(&c, &bucket, "a é.txt", b"plain").await;
    let only = c.list_versions(&bucket, "a é.txt").await.unwrap();
    assert_eq!((only.len(), only[0].current), (1, true), "no versioning: just the file");

    // Overwriting would lose the content while versioning is off.
    let e = c.restore_version(&bucket, "a é.txt", &only[0].id).await.unwrap_err();
    assert!(e.to_string().contains("versioning is turned off"), "{e}");

    set_versioning(&bucket, Enabled).await;
    put(&c, &bucket, "a é.txt", b"second!").await;
    put(&c, &bucket, "a é.txt.bak", b"another file").await;
    let sizes = |v: &[FileVersion]| v.iter().map(|v| (v.current, v.size.unwrap())).collect::<Vec<_>>();
    let versions = c.list_versions(&bucket, "a é.txt").await.unwrap();
    assert_eq!(sizes(&versions), [(true, 7), (false, 5)]);

    let dest = std::env::temp_dir().join(format!("abc-s3-version-{}", new_account_id()));
    let old = &versions[1].id;
    download_version(&c, &bucket, "a é.txt", old, &dest, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"plain");
    std::fs::remove_file(&dest).unwrap();

    c.restore_version(&bucket, "a é.txt", old).await.unwrap();
    assert_eq!(get(&c, &bucket, "a é.txt").await, b"plain");
    let after = c.list_versions(&bucket, "a é.txt").await.unwrap();
    assert_eq!(sizes(&after), [(true, 5), (false, 7), (false, 5)], "nothing is lost");

    // The storage class comes back too. (Not tested: suspended versioning,
    // which this server handles unlike S3.)
    let ia = aws_sdk_s3::types::StorageClass::StandardIa;
    sdk().put_object().bucket(&bucket).key("ia").storage_class(ia).body(b"ia".to_vec().into()).send().await.unwrap();
    put(&c, &bucket, "ia", b"plain").await;
    let old = c.list_versions(&bucket, "ia").await.unwrap()[1].clone();
    c.restore_version(&bucket, "ia", &old.id).await.unwrap();
    assert_eq!(c.properties(&bucket, "ia").await.unwrap().access_tier.as_deref(), Some("STANDARD_IA"));
}

/// Real connections cut again and again: both directions go on where they
/// were, and nothing is sent twice that need not be.
#[tokio::test]
#[ignore = "needs an S3 test server"]
async fn transfers_survive_cut_connections() {
    const MIB: u64 = 1024 * 1024;
    let direct = client();
    let container = fresh_bucket(&direct).await;
    let dir = std::env::temp_dir().join(format!("abc-cut-{}", new_account_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (path, dest) = (dir.join("big.bin"), dir.join("back.bin"));
    let mut data = vec![0u8; 100 * MIB as usize + 7];
    getrandom::fill(&mut data).unwrap();
    std::fs::write(&path, &data).unwrap();
    let cancel = CancelToken::new();

    let proxy = FlakyProxy::start("127.0.0.1:5566", 45 * MIB as i64, 2).await;
    let c = through(&proxy);
    resume_upload(&c, &container, "big.bin", &path, &Checkpoint::default(), Arc::new(|_| {}), &cancel).await.unwrap();
    assert_eq!(proxy.cuts_made.load(Ordering::SeqCst), 2);
    let sent = proxy.passed.load(Ordering::SeqCst);
    assert!(sent < 175 * MIB, "sent {} MiB", sent / MIB); // up to 4 pieces of 8 MiB are lost per cut

    let proxy = FlakyProxy::start("127.0.0.1:5566", 45 * MIB as i64, 2).await;
    let c = through(&proxy);
    resume_download(&c, &container, "big.bin", None, &dest, &Checkpoint::default(), Arc::new(|_| {}), &cancel).await.unwrap();
    assert_eq!(proxy.cuts_made.load(Ordering::SeqCst), 2);
    assert!(std::fs::read(&dest).unwrap() == data, "same content");

    // Stopped, saved, and continued by a new client; then given up.
    let point = Checkpoint::default();
    let stop = CancelToken::new();
    let s = stop.clone();
    let at_40: ReportFn = Arc::new(move |p| {
        if matches!(p, Progress::Done(n) if n >= 40 * MIB) {
            s.cancel();
        }
    });
    let r = resume_upload(&direct, &container, "two.bin", &path, &point, at_40, &stop).await;
    assert!(matches!(r, Err(TransferError::Cancelled)), "{r:?}");
    let saved = serde_json::to_string(&point.get().unwrap()).unwrap();
    let point = Checkpoint::new(serde_json::from_str(&saved).unwrap());
    let first = Arc::new(std::sync::Mutex::new(None));
    let f = first.clone();
    let note: ReportFn = Arc::new(move |p| {
        f.lock().unwrap().get_or_insert(p);
    });
    resume_upload(&client(), &container, "two.bin", &path, &point, note, &cancel).await.unwrap();
    assert!(matches!(*first.lock().unwrap(), Some(Progress::Done(n)) if n >= 40 * MIB), "{first:?}");
    download_blob(&direct, &container, "two.bin", &dest, Arc::new(|_| {}), &cancel).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == data);

    let _ = std::fs::remove_dir_all(dir);
    remove_bucket(&direct, &container).await;
}

#[tokio::test]
#[ignore = "needs an S3 test server"]
async fn a_forgotten_upload_starts_over_and_a_changed_object_is_noticed() {
    let c = client();
    let bucket = fresh_bucket(&c).await;
    let dir = std::env::temp_dir().join(format!("abc-s3-{}", new_account_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("big.bin");
    std::fs::write(&path, vec![7u8; 9 * 1024 * 1024]).unwrap();
    let slot = SessionSlot::new(Some(UploadSession { id: "gone".into(), secret: false }), |_| {});
    c.upload(&bucket, "big.bin", &path, &slot, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    assert_ne!(slot.get().unwrap().id, "gone");

    let d = c.download_from(&bucket, "big.bin", None).await.unwrap();
    let from = ContinueFrom { offset: 5, etag: d.etag.unwrap() };
    let rest = c.download_from(&bucket, "big.bin", Some(&from)).await.unwrap();
    assert_eq!((rest.start, rest.size), (5, Some(9 * 1024 * 1024)));
    put(&c, &bucket, "big.bin", b"something else").await;
    let e = c.download_from(&bucket, "big.bin", Some(&from)).await.err().unwrap();
    assert_eq!(e.kind(), ErrorKind::Changed, "{e}");
    let _ = std::fs::remove_dir_all(dir);
    remove_bucket(&c, &bucket).await;
}

#[tokio::test]
#[ignore]
async fn details_change_only_what_is_asked() {
    use azure_blob_core::storage::{DetailsChange, Headers};
    use aws_sdk_s3::{primitives::DateTime, types::{ObjectCannedAcl, StorageClass}};
    let c = client();
    let bucket = fresh_bucket(&c).await;
    let sdk = sdk();
    sdk.put_object()
        .bucket(&bucket)
        .key("a b.txt")
        .body(b"hello".to_vec().into())
        .content_type("text/plain")
        .content_language("en")
        .expires(DateTime::from_secs(2_000_000_000))
        .metadata("project", "Apollo 11")
        .tagging("state=draft")
        .storage_class(StorageClass::StandardIa)
        .acl(ObjectCannedAcl::PublicRead)
        .send()
        .await
        .unwrap();
    let one = |k: &str, v: Option<&str>| [(k.to_string(), v.map(str::to_owned))].into();
    let change = DetailsChange {
        headers: Headers { content_type: Some("text/markdown".into()), ..Default::default() },
        metadata: one("cost-centre", Some("7")),
        tags: one("team", Some("red")),
    };
    let r = ops::set_details(&c, &bucket, &["a b.txt".into()], &[], change).await.unwrap();
    assert_eq!((r.succeeded, r.failed.len()), (1, 0), "{:?}", r.failed);

    let d = c.details(&bucket, "a b.txt").await.unwrap();
    assert_eq!((d.headers.content_type.as_deref(), d.headers.content_language.as_deref()), (Some("text/markdown"), Some("en")));
    assert_eq!(d.metadata.into_iter().collect::<Vec<_>>(), [("cost-centre".into(), "7".into()), ("project".into(), "Apollo 11".to_string())]);
    assert_eq!(d.tags.unwrap().into_iter().collect::<Vec<_>>(), [("state".into(), "draft".into()), ("team".into(), "red".to_string())]);
    let head = sdk.head_object().bucket(&bucket).key("a b.txt").send().await.unwrap();
    assert_eq!(head.storage_class(), Some(&StorageClass::StandardIa));
    assert!(head.expires_string().is_some());
    let acl = sdk.get_object_acl().bucket(&bucket).key("a b.txt").send().await.unwrap();
    assert!(acl.grants().iter().any(|g| g.grantee().and_then(|g| g.uri()).is_some()), "still public");
    assert_eq!(get(&c, &bucket, "a b.txt").await, b"hello");

    let change = DetailsChange {
        headers: Headers { content_language: Some(String::new()), ..Default::default() },
        metadata: one("project", None),
        tags: [("state".to_string(), None), ("team".to_string(), None)].into(),
    };
    ops::set_details(&c, &bucket, &["a b.txt".into()], &[], change).await.unwrap();
    let d = c.details(&bucket, "a b.txt").await.unwrap();
    assert_eq!((d.headers.content_language, d.metadata.len(), d.tags.unwrap().len()), (None, 1, 0));
    remove_bucket(&c, &bucket).await;
}

#[tokio::test]
#[ignore]
async fn sync_finds_only_what_changed() {
    let c = client();
    let bucket = fresh_bucket(&c).await;
    let dir = std::env::temp_dir().join(format!("abc-s3-sync-{}", new_account_id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a"), "one").unwrap();
    std::fs::write(dir.join("b"), "two").unwrap();
    // The service's dates are whole seconds.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    for name in ["a", "b", "there only"] {
        put(&c, &bucket, &format!("p/{name}"), if name == "a" { b"one" } else { b"two" }).await;
    }
    let steps = async |way| {
        let remote = Folder { storage: &c, container: &bucket, prefix: "p/" };
        let p = plan(dir.clone(), remote, way, &|_| {}, &CancelToken::new()).await.unwrap().unwrap();
        (p.steps.into_iter().map(|s| (s.difference.kind, s.difference.path)).collect::<Vec<_>>(), p.same)
    };
    assert_eq!(steps(Direction::Up).await, (vec![(Kind::Extra, "there only".into())], 2));
    tokio::time::sleep(Duration::from_millis(1100)).await;
    std::fs::write(dir.join("a"), "longer").unwrap();
    assert_eq!(steps(Direction::Up).await, (vec![(Kind::Size, "a".into()), (Kind::Extra, "there only".into())], 1));
    let down = steps(Direction::Down).await.0;
    assert_eq!(down[0], (Kind::Missing, "there only".into()));
    assert!(down.contains(&(Kind::Conflict, "a".into())), "the change here is not to be undone: {down:?}");
    std::fs::remove_dir_all(dir).unwrap();
    remove_bucket(&c, &bucket).await;
}
