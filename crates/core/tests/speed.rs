//! The speed limits, by the clock. In a file of its own because they apply to
//! the whole process: run with `--test-threads=1`. The ignored tests need the
//! servers described in `azurite.rs` and `s3.rs`.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use azure_blob_core::{
    accounts::new_account_id,
    backends::{
        graph::{DriveSet, GraphClient, TokenSource},
        s3::{S3Client, S3Config},
    },
    client_from_conn_string,
    speed::{DOWNLOADS, SLOWEST, UPLOADS},
    storage::{self, CancelToken, TransferError},
    transfers::{download_blob, resume_upload, Checkpoint},
    ConnectionString, Storage,
};
use serde_json::json;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

const MIB: usize = 1024 * 1024;

fn content(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 % 251) as u8).collect()
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("abc-speed-{}", new_account_id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn up(s: &dyn Storage, container: &str, name: &str, file: &Path) -> Duration {
    let start = Instant::now();
    s.upload_file(container, name, file, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    start.elapsed()
}

async fn down(s: &dyn Storage, container: &str, name: &str, file: &Path) -> Duration {
    let start = Instant::now();
    download_blob(s, container, name, file, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    start.elapsed()
}

/// 12 MiB (two blocks) and 3 MiB (one request) at 4 MiB/s, both ways.
async fn keeps_to_the_limit(s: &dyn Storage, container: &str) {
    let dir = temp_dir();
    let (local, back) = (dir.join("f.bin"), dir.join("back.bin"));
    for size in [12 * MIB, 3 * MIB] {
        let data = content(size);
        std::fs::write(&local, &data).unwrap();
        let expected = Duration::from_secs_f64(size as f64 / (4 * MIB) as f64);
        let fits = |t: Duration| t > expected.mul_f64(0.85) && t < expected + Duration::from_secs(2);

        UPLOADS.set(Some(4 * MIB as u64));
        let t = up(s, container, "limited", &local).await;
        assert!(fits(t), "upload of {size} took {t:?}");
        UPLOADS.set(None);

        DOWNLOADS.set(Some(4 * MIB as u64));
        let t = down(s, container, "limited", &back).await;
        assert!(fits(t), "download of {size} took {t:?}");
        DOWNLOADS.set(None);
        assert!(std::fs::read(&back).unwrap() == data, "same content");
    }

    // Pausing does not wait for the block being sent (80 s at this speed).
    std::fs::write(&local, content(12 * MIB)).unwrap();
    UPLOADS.set(Some(SLOWEST));
    let cancel = CancelToken::new();
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        c.cancel();
    });
    let start = Instant::now();
    let point = Checkpoint::default();
    let r = resume_upload(s, container, "paused", &local, &point, Arc::new(|_| {}), &cancel).await;
    assert!(matches!(r, Err(TransferError::Cancelled)), "{r:?}");
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    UPLOADS.set(None);
    assert!(point.get().is_some(), "can go on");
    resume_upload(s, container, "paused", &local, &point, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    down(s, container, "paused", &back).await;
    assert!(std::fs::read(&back).unwrap() == content(12 * MIB), "same content");
    std::fs::remove_dir_all(dir).unwrap();
}

fn azurite() -> impl Storage {
    client_from_conn_string(&ConnectionString::parse("UseDevelopmentStorage=true").unwrap()).unwrap()
}

#[tokio::test]
#[ignore = "needs Azurite"]
async fn azure_keeps_to_the_limit() {
    let c = azurite();
    let container = format!("t{}", new_account_id());
    c.create_root(&container).await.unwrap();
    keeps_to_the_limit(&c, &container).await;
    c.delete_root(&container).await.unwrap();
}

/// Takes 80 seconds: longer than the Azure SDK's own client gives a request.
#[tokio::test]
#[ignore = "needs Azurite; slow"]
async fn a_block_on_a_slow_connection_is_not_given_up() {
    let c = azurite();
    let container = format!("t{}", new_account_id());
    c.create_root(&container).await.unwrap();
    let dir = temp_dir();
    let (local, back) = (dir.join("f.bin"), dir.join("back.bin"));
    std::fs::write(&local, content(8 * MIB)).unwrap();
    UPLOADS.set(Some(SLOWEST));
    let t = up(&c, &container, "slow", &local).await;
    UPLOADS.set(None);
    assert!(t > Duration::from_secs(75) && t < Duration::from_secs(90), "{t:?}");
    down(&c, &container, "slow", &back).await;
    assert!(std::fs::read(&back).unwrap() == content(8 * MIB));
    std::fs::remove_dir_all(dir).unwrap();
    c.delete_root(&container).await.unwrap();
}

#[tokio::test]
#[ignore = "needs an S3 test server"]
async fn s3_keeps_to_the_limit() {
    let c = S3Client::new(&S3Config {
        access_key_id: "testing".into(),
        secret_access_key: "testing".into(),
        region: "us-east-1".into(),
        endpoint: Some("http://127.0.0.1:5566".into()),
        bucket: None,
    })
    .unwrap();
    let bucket = format!("t{}", new_account_id());
    c.create_root(&bucket).await.unwrap();
    keeps_to_the_limit(&c, &bucket).await;
    for name in ["limited", "paused"] {
        c.delete(&bucket, name).await.unwrap();
    }
    c.delete_root(&bucket).await.unwrap();
}

struct FixedToken;

#[async_trait]
impl TokenSource for FixedToken {
    async fn token(&self) -> storage::Result<String> {
        Ok("tok".into())
    }
}

#[tokio::test]
async fn graph_keeps_to_the_limit() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/me/drives"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "value": [{ "id": "d1", "name": "Documents" }] })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drives/d1/root:/docs"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "id": "x", "name": "docs", "folder": {} })))
        .mount(&server)
        .await;
    Mock::given(method("PUT")).respond_with(ResponseTemplate::new(201).set_body_json(json!({}))).mount(&server).await;
    let c = GraphClient::with_base(Arc::new(FixedToken), DriveSet::Mine, &server.uri());
    let dir = temp_dir();
    let local = dir.join("f.bin");
    std::fs::write(&local, content(2 * MIB)).unwrap();
    UPLOADS.set(Some(2 * MIB as u64));
    let t = up(&c, "Documents", "docs/f.bin", &local).await;
    UPLOADS.set(None);
    assert!(t > Duration::from_millis(850) && t < Duration::from_secs(3), "{t:?}");
    let puts: Vec<_> = server.received_requests().await.unwrap().into_iter().filter(|r| r.method.as_str() == "PUT").collect();
    assert_eq!(puts.len(), 1);
    assert!(puts[0].body == content(2 * MIB), "same content");
    assert_eq!(puts[0].headers.get("content-length").unwrap(), &(2 * MIB).to_string());
    assert!(puts[0].headers.get("transfer-encoding").is_none());
    std::fs::remove_dir_all(dir).unwrap();
}
