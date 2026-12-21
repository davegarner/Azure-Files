//! Live probe of folder operations on a hierarchical-namespace (ADLS Gen2)
//! account, using the same `ops` functions the app calls. Works in
//! `<CONTAINER>/_selftest/` and cleans up after itself.
//!
//! ```sh
//! CONN_FILE=/path/to/conn.txt CONTAINER=c cargo run -p azure-blob-core --example hns_probe
//! ```

use azure_blob_core::{
    accounts::new_account_id,
    client_from_conn_string, list_folder,
    ops::{self, BulkAction},
    transfers::list_all_under,
    ConnectionString,
};
use azure_core::http::RequestContent;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cs = ConnectionString::parse(&std::fs::read_to_string(std::env::var("CONN_FILE")?)?)?;
    let c = client_from_conn_string(&cs)?;
    let container = std::env::var("CONTAINER")?;
    println!("hns = {}", c.is_hns(&container).await?);

    let id = new_account_id();
    let parent = "_selftest/";
    let folder = ops::create_folder(&c, &container, parent, &format!("hns-{id}")).await?;
    let sub = ops::create_folder(&c, &container, &folder, "sub").await?;
    println!("create_folder twice -> {:?}", ops::create_folder(&c, &container, parent, &format!("hns-{id}")).await.err());
    c.service
        .blob_container_client(&container)
        .blob_client(&format!("{sub}a.txt"))
        .upload(RequestContent::from(b"hello".to_vec()), None)
        .await?;

    let files = list_all_under(&c, &container, &folder).await?;
    println!("list_all_under (download set): {:?}", files.iter().map(|b| &b.name).collect::<Vec<_>>());

    let plan = ops::plan_rename(&c, &container, &folder, &format!("hns-{id}-renamed")).await?;
    println!("plan: {:?}", plan);
    let r = ops::run_renames(&c, &container, plan).await;
    println!("rename: ok={} failed={:?}", r.succeeded, r.failed);
    let renamed = format!("{parent}hns-{id}-renamed/");
    let root = list_folder(&c, &container, parent, None, 5000, false).await?;
    println!(
        "after rename: old visible={} new visible={}",
        root.folders.contains(&folder),
        root.folders.contains(&renamed)
    );

    let _ = ops::create_folder(&c, &container, parent, &format!("hns-{id}")).await?;
    println!("conflicting folder rename -> {:?}", ops::plan_rename(&c, &container, &renamed, &format!("hns-{id}")).await.err());
    ops::delete_selection(&c, &container, &[], &[folder.clone()]).await?;

    let r = ops::delete_selection(&c, &container, &[], &[renamed.clone()]).await?;
    println!("delete folder: ok={} failed={:?}", r.succeeded, r.failed);
    let root = list_folder(&c, &container, parent, None, 5000, false).await?;
    println!("after delete: visible={}", root.folders.contains(&renamed));
    let deleted_view = list_folder(&c, &container, parent, None, 5000, true).await?;
    let entry = deleted_view.blobs.iter().find(|b| format!("{}/", b.name) == renamed);
    println!("deleted view entry: {:?}", entry.map(|b| (b.deleted, b.is_directory, b.remaining_retention_days)));

    if let Some(e) = entry {
        let r = ops::bulk(&c, &container, vec![e.name.clone()], BulkAction::Restore).await;
        println!("restore: ok={} failed={:?}", r.succeeded, r.failed);
        let back = list_all_under(&c, &container, &renamed).await?;
        println!("restored files: {:?}", back.iter().map(|b| &b.name).collect::<Vec<_>>());
        ops::delete_selection(&c, &container, &[], &[renamed.clone()]).await?;
    }
    println!("PROBE DONE");
    Ok(())
}
