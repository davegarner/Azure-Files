//! Integration tests against the Azurite storage emulator. Ignored by default.
//!
//! ```sh
//! npx azurite-blob --silent --skipApiVersionCheck --location <tmpdir> &
//! cargo test -p azure-blob-core --test azurite -- --ignored --test-threads=1
//! ```

use std::sync::Arc;

use azure_blob_core::{
    accounts::new_account_id,
    client_from_conn_string, list_container_names, list_folder,
    ops::{self, BulkAction},
    transfers::{download_blob, upload_file, CancelToken},
    AccountClient, ConnectionString,
};

fn client() -> AccountClient {
    client_from_conn_string(&ConnectionString::parse("UseDevelopmentStorage=true").unwrap()).unwrap()
}

async fn fresh_container(c: &AccountClient) -> String {
    let name = format!("t{}", new_account_id());
    ops::create_container(c, &name).await.expect("create container (is Azurite running?)");
    name
}

async fn put(c: &AccountClient, container: &str, name: &str, data: &[u8]) {
    let dir = std::env::temp_dir().join(format!("abc-azurite-{}", new_account_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("f");
    std::fs::write(&path, data).unwrap();
    upload_file(c, container, name, &path, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

async fn names(c: &AccountClient, container: &str, prefix: &str) -> (Vec<String>, Vec<String>) {
    let p = list_folder(c, container, prefix, None, 5000, false).await.unwrap();
    (p.folders, p.blobs.into_iter().map(|b| b.name).collect())
}

#[tokio::test]
#[ignore]
async fn container_lifecycle() {
    let c = client();
    let name = fresh_container(&c).await;
    assert!(list_container_names(&c).await.unwrap().contains(&name));
    ops::delete_container(&c, &name).await.unwrap();
    assert!(!list_container_names(&c).await.unwrap().contains(&name));
}

#[tokio::test]
#[ignore]
async fn upload_download_roundtrip_small_and_multiblock() {
    let c = client();
    let container = fresh_container(&c).await;
    for size in [5usize, 9 * 1024 * 1024 + 7] {
        let mut data = vec![0u8; size];
        getrandom::fill(&mut data).unwrap();
        put(&c, &container, "dir/blob.bin", &data).await;
        let dest = std::env::temp_dir().join(format!("abc-dl-{}", new_account_id()));
        download_blob(&c, &container, "dir/blob.bin", &dest, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data, "size {size}");
        let _ = std::fs::remove_file(dest);
    }
    ops::delete_container(&c, &container).await.unwrap();
}

#[tokio::test]
#[ignore]
async fn folders_rename_and_delete() {
    let c = client();
    let container = fresh_container(&c).await;
    put(&c, &container, "docs/a.txt", b"a").await;
    put(&c, &container, "docs/sub/b.txt", b"b").await;
    put(&c, &container, "top.txt", b"t").await;

    // New folder placeholder.
    let prefix = ops::create_folder(&c, &container, "", "empty").await.unwrap();
    assert_eq!(prefix, "empty/");
    assert!(ops::create_folder(&c, &container, "", "empty").await.is_err(), "duplicate folder must fail");
    let (folders, files) = names(&c, &container, "").await;
    assert_eq!(folders, vec!["docs/", "empty/"]);
    assert_eq!(files, vec!["top.txt"]);

    // Rename a file.
    let plan = ops::plan_rename(&c, &container, "top.txt", "renamed.txt").await.unwrap();
    assert_eq!(plan.len(), 1);
    assert!(!plan[0].exists);
    let r = ops::run_renames(&c, &container, plan).await;
    assert_eq!((r.succeeded, r.failed.len()), (1, 0));
    assert_eq!(names(&c, &container, "").await.1, vec!["renamed.txt"]);

    // Rename a folder (recursive), then detect a conflict.
    let plan = ops::plan_rename(&c, &container, "docs/", "papers").await.unwrap();
    assert_eq!(plan.iter().map(|i| i.to.as_str()).collect::<Vec<_>>(), vec!["papers/a.txt", "papers/sub/b.txt"]);
    assert_eq!(ops::run_renames(&c, &container, plan).await.succeeded, 2);
    assert_eq!(names(&c, &container, "").await.0, vec!["empty/", "papers/"]);
    assert_eq!(names(&c, &container, "papers/").await, (vec!["papers/sub/".to_string()], vec!["papers/a.txt".to_string()]));

    put(&c, &container, "x.txt", b"x").await;
    let plan = ops::plan_rename(&c, &container, "x.txt", "renamed.txt").await.unwrap();
    assert!(plan[0].exists, "conflict with existing renamed.txt must be reported");
    assert!(ops::plan_rename(&c, &container, "papers/", "papers").await.is_err(), "same name must be rejected");

    // Bulk delete a folder.
    let targets = ops::expand_targets(&c, &container, &[], &["papers/".into()], false).await.unwrap();
    assert_eq!(targets.len(), 2);
    let r = ops::bulk(&c, &container, targets, BulkAction::Delete).await;
    assert_eq!((r.succeeded, r.failed.len()), (2, 0));
    assert_eq!(names(&c, &container, "").await.0, vec!["empty/"]);

    ops::delete_container(&c, &container).await.unwrap();
}

/// existing_names gives the same answer as one HEAD per name, whichever way
/// it gets there: full listing, listing cut short by its budget, or HEADs.
#[tokio::test]
#[ignore = "needs Azurite"]
async fn existing_names_matches_head_per_name() {
    use azure_blob_core::listing::existing_names_with;
    use std::collections::HashSet;

    let c = client();
    let container = fresh_container(&c).await;
    // 60 existing files in nested folders, plus a sibling folder outside the batch.
    for i in 0..60 {
        put(&c, &container, &format!("dest/sub{}/f{i}.txt", i % 3), b"x").await;
    }
    put(&c, &container, "other/f0.txt", b"x").await;
    // Ask about the 60 plus 60 that don't exist, in the same folders.
    let mut names: Vec<String> = (0..60).map(|i| format!("dest/sub{}/f{i}.txt", i % 3)).collect();
    names.extend((0..60).map(|i| format!("dest/sub{}/new{i}.txt", i % 3)));
    let expected: HashSet<String> = names[..60].iter().cloned().collect();

    let full = existing_names_with(&c, &container, &names, 10, None).await.unwrap();
    assert_eq!(full, expected, "complete listing");
    let cut_short = existing_names_with(&c, &container, &names, 2, Some(7)).await.unwrap();
    assert_eq!(cut_short, expected, "listing cut short, rest by HEAD");
    let few = existing_names_with(&c, &container, &names[55..65], 10, None).await.unwrap();
    assert_eq!(few, names[55..60].iter().cloned().collect::<HashSet<_>>(), "few names: HEAD only");
    let none = existing_names_with(&c, &container, &(0..80).map(|i| format!("nowhere/{i}")).collect::<Vec<_>>(), 10, None)
        .await
        .unwrap();
    assert!(none.is_empty(), "folder that doesn't exist");
}
