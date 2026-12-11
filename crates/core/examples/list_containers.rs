//! Live smoke test: list containers, then the root "folder" of each
//! container, using a connection string.
//!
//! Reads the connection string from the file named by env var `CONN_FILE`
//! (keep that file outside the repo). Optional `PREFIX` lists a sub-folder.
//!
//! ```sh
//! CONN_FILE=/path/to/conn.txt cargo run -p azure-blob-core --example list_containers
//! ```

use azure_blob_core::{client_from_conn_string, list_container_names, list_folder, ConnectionString};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::var("CONN_FILE").map_err(|_| "set CONN_FILE to a file containing the connection string")?;
    let prefix = std::env::var("PREFIX").unwrap_or_default();
    let cs = ConnectionString::parse(&std::fs::read_to_string(path)?)?;
    println!("account: {:?}", cs);
    let client = client_from_conn_string(&cs)?;
    let names = list_container_names(&client).await?;
    for n in &names {
        println!("container: {n}");
        let page = list_folder(&client, n, &prefix, None, 50, false).await?;
        for f in &page.folders {
            println!("  [dir]  {f}");
        }
        for b in &page.blobs {
            println!("  [file] {} ({} bytes, {:?})", b.name, b.size, b.content_type);
        }
        println!("  next_marker: {:?}", page.next_marker);
    }
    println!("OK: {} containers", names.len());
    Ok(())
}
