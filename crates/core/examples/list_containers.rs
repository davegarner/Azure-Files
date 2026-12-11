//! Live smoke test: list containers using a connection string.
//!
//! Reads the connection string from the file named by env var `CONN_FILE`
//! (keep that file outside the repo).
//!
//! ```sh
//! CONN_FILE=/path/to/conn.txt cargo run -p azure-blob-core --example list_containers
//! ```

use azure_blob_core::{list_container_names, service_client_from_conn_string, ConnectionString};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::var("CONN_FILE").map_err(|_| "set CONN_FILE to a file containing the connection string")?;
    let cs = ConnectionString::parse(&std::fs::read_to_string(path)?)?;
    println!("account: {:?}", cs);
    let client = service_client_from_conn_string(&cs)?;
    let names = list_container_names(&client).await?;
    for n in &names {
        println!("container: {n}");
    }
    println!("OK: {} containers", names.len());
    Ok(())
}
