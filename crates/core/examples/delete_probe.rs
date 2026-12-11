//! Live probe of delete / soft-delete / restore against a real account.
//! Creates `_selftest/delete-probe-<id>.txt`, deletes it, checks it lists as
//! deleted (if soft-delete is on), restores it, then deletes it again.
//!
//! ```sh
//! CONN_FILE=/path/to/conn.txt CONTAINER=my-container cargo run -p azure-blob-core --example delete_probe
//! ```

use azure_blob_core::{
    client_from_conn_string, list_folder,
    ops::{bulk, delete_policy, BulkAction},
    ConnectionString,
};
use azure_core::http::RequestContent;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cs = ConnectionString::parse(&std::fs::read_to_string(std::env::var("CONN_FILE")?)?)?;
    let container = std::env::var("CONTAINER")?;
    let client = client_from_conn_string(&cs)?;

    let policy = delete_policy(&client).await;
    println!("policy: {policy:?}");

    let name = format!("_selftest/delete-probe-{}.txt", azure_blob_core::accounts::new_account_id());
    client
        .service
        .blob_container_client(&container)
        .blob_client(&name)
        .upload(RequestContent::from(b"probe".to_vec()), None)
        .await?;

    let state = |deleted: bool| {
        let (client, container, name) = (&client, &container, &name);
        async move {
            let page = list_folder(client, container, "_selftest/", None, 5000, deleted).await?;
            Ok::<_, azure_core::Error>(page.blobs.into_iter().find(|b| &b.name == name).map(|b| (b.deleted, b.remaining_retention_days)))
        }
    };
    println!("after upload      : live={:?}", state(false).await?);

    let r = bulk(&client, &container, vec![name.clone()], BulkAction::Delete).await;
    println!("delete            : ok={} failed={:?}", r.succeeded, r.failed);
    println!("after delete      : live={:?} with_deleted={:?}", state(false).await?, state(true).await?);

    if policy.soft_delete_enabled {
        let r = bulk(&client, &container, vec![name.clone()], BulkAction::Restore).await;
        println!("restore           : ok={} failed={:?}", r.succeeded, r.failed);
        println!("after restore     : live={:?}", state(false).await?);
        let r = bulk(&client, &container, vec![name.clone()], BulkAction::Delete).await;
        println!("final delete      : ok={} failed={:?}", r.succeeded, r.failed);
        if policy.allow_permanent_delete {
            let r = bulk(&client, &container, vec![name.clone()], BulkAction::Purge).await;
            println!("purge             : purged={} not_purgeable={:?} failed={:?}", r.purged, r.not_purgeable, r.failed);
        }
    }
    println!("PROBE DONE");
    Ok(())
}
