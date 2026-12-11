//! Diagnostic: flat listing (recursive, including soft-deleted) under PREFIX.
//! Names are printed with {:?} so odd characters are visible.
//!
//! ```sh
//! CONN_FILE=/path/to/conn.txt CONTAINER=c PREFIX=folder/ cargo run -p azure-blob-core --example list_flat
//! ```

use azure_blob_core::{client_from_conn_string, listing::list_flat, ConnectionString};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cs = ConnectionString::parse(&std::fs::read_to_string(std::env::var("CONN_FILE")?)?)?;
    let client = client_from_conn_string(&cs)?;
    let container = std::env::var("CONTAINER")?;
    let prefix = std::env::var("PREFIX").unwrap_or_default();
    for b in list_flat(&client, &container, &prefix, true).await? {
        println!("{:?} size={} deleted={}", b.name, b.size, b.deleted);
    }
    Ok(())
}
