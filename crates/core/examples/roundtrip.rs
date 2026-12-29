//! Live round trip: upload a random file (multi-block), download it, compare
//! SHA-256, then delete the test blob.
//!
//! ```sh
//! CONN_FILE=/path/to/conn.txt CONTAINER=my-container SIZE_MB=20 \
//!   cargo run -p azure-blob-core --example roundtrip
//! ```

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

use azure_blob_core::{
    client_from_conn_string,
    storage::CancelToken,
    transfers::download_blob,
    ConnectionString, Storage,
};
use sha2::{Digest, Sha256};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cs = ConnectionString::parse(&std::fs::read_to_string(std::env::var("CONN_FILE")?)?)?;
    let container = std::env::var("CONTAINER")?;
    let size_mb: usize = std::env::var("SIZE_MB").ok().and_then(|s| s.parse().ok()).unwrap_or(20);
    let client = client_from_conn_string(&cs)?;

    let dir = std::env::temp_dir().join(format!("abc-roundtrip-{}", azure_blob_core::accounts::new_account_id()));
    std::fs::create_dir_all(&dir)?;
    let src = dir.join("upload.bin");
    let mut data = vec![0u8; size_mb * 1024 * 1024 + 12345]; // deliberately not block-aligned
    getrandom::fill(&mut data)?;
    std::fs::write(&src, &data)?;
    let want = hex(&Sha256::digest(&data));

    let blob = format!("_selftest/roundtrip-{}.bin", azure_blob_core::accounts::new_account_id());
    let sent = Arc::new(AtomicU64::new(0));
    let s2 = sent.clone();
    let t = std::time::Instant::now();
    client.upload_file(&container, &blob, &src, Arc::new(move |n| { s2.fetch_add(n, Ordering::Relaxed); }), &CancelToken::new()).await?;
    println!("uploaded {} bytes (progress reported {}) in {:.1}s", data.len(), sent.load(Ordering::Relaxed), t.elapsed().as_secs_f64());

    let dst = dir.join("download.bin");
    let got_bytes = Arc::new(AtomicU64::new(0));
    let g2 = got_bytes.clone();
    let t = std::time::Instant::now();
    download_blob(&client, &container, &blob, &dst, Arc::new(move |n| { g2.fetch_add(n, Ordering::Relaxed); }), &CancelToken::new()).await?;
    println!("downloaded (progress reported {}) in {:.1}s", got_bytes.load(Ordering::Relaxed), t.elapsed().as_secs_f64());

    let got = hex(&Sha256::digest(std::fs::read(&dst)?));
    client.service.blob_container_client(&container).blob_client(&blob).delete(None).await?;
    let _ = std::fs::remove_dir_all(&dir);
    println!("sha256 upload  : {want}\nsha256 download: {got}");
    if want == got {
        println!("ROUNDTRIP OK");
        Ok(())
    } else {
        Err("hash mismatch".into())
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
