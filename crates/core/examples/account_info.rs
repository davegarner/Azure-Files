//! Diagnostic: account kind / hierarchical namespace, and the metadata of one
//! blob (BLOB env var), e.g. to see `hdi_isfolder` on HNS directory blobs.
//!
//! ```sh
//! CONN_FILE=/path/to/conn.txt CONTAINER=c BLOB=folder cargo run -p azure-blob-core --example account_info
//! ```

use azure_blob_core::{client_from_conn_string, ConnectionString};
use azure_storage_blob::models::{BlobClientGetPropertiesResultHeaders, BlobServiceClientGetAccountInfoResultHeaders};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cs = ConnectionString::parse(&std::fs::read_to_string(std::env::var("CONN_FILE")?)?)?;
    let client = client_from_conn_string(&cs)?;
    let info = client.service.get_account_info(None).await?;
    println!("account_kind={:?} hns={:?}", info.account_kind()?, info.is_hierarchical_namespace_enabled()?);
    if let (Ok(container), Ok(blob)) = (std::env::var("CONTAINER"), std::env::var("BLOB")) {
        let props = client.service.blob_container_client(&container).blob_client(&blob).get_properties(None).await?;
        println!("{blob:?} metadata={:?}", props.metadata()?);
    }
    Ok(())
}
