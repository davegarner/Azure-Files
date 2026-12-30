//! Integration tests against the Azurite storage emulator. Ignored by default.
//!
//! ```sh
//! npx azurite-blob --silent --skipApiVersionCheck --location <tmpdir> &
//! cargo test -p azure-blob-core --test azurite -- --ignored --test-threads=1
//! ```

mod common;

use std::{
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

use azure_blob_core::{
    accounts::new_account_id,
    client_from_conn_string,
    ops::{self, BulkAction, OpError},
    storage::{CancelToken, LinkRequest, TransferError},
    transfers::{download_blob, download_version, read_start, resume_download, resume_upload, Checkpoint, Progress, ReportFn},
    compare::{Folder, Kind},
    sync::{plan, Direction, Plan},
    usage::{usage, Groups, Total},
    AccountClient, ConnectionString, Storage,
};

use common::FlakyProxy;

fn client() -> AccountClient {
    client_from_conn_string(&ConnectionString::parse("UseDevelopmentStorage=true").unwrap()).unwrap()
}

fn through(proxy: &FlakyProxy) -> AccountClient {
    // The emulator's well-known account.
    let text = format!(
        "DefaultEndpointsProtocol=http;AccountName=devstoreaccount1;AccountKey=Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==;BlobEndpoint=http://127.0.0.1:{}/devstoreaccount1;",
        proxy.port
    );
    client_from_conn_string(&ConnectionString::parse(&text).unwrap()).unwrap()
}

async fn fresh_container(c: &AccountClient) -> String {
    let name = format!("t{}", new_account_id());
    c.create_root(&name).await.expect("create container (is Azurite running?)");
    name
}

async fn put(c: &AccountClient, container: &str, name: &str, data: &[u8]) {
    let dir = std::env::temp_dir().join(format!("abc-azurite-{}", new_account_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("f");
    std::fs::write(&path, data).unwrap();
    c.upload_file(container, name, &path, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

async fn names(c: &AccountClient, container: &str, prefix: &str) -> (Vec<String>, Vec<String>) {
    let p = c.list_folder(container, prefix, None, 5000, false).await.unwrap();
    (p.folders, p.blobs.into_iter().map(|b| b.name).collect())
}

#[tokio::test]
#[ignore]
async fn container_lifecycle() {
    let c = client();
    let name = fresh_container(&c).await;
    assert!(c.list_roots().await.unwrap().contains(&name));
    c.delete_root(&name).await.unwrap();
    assert!(!c.list_roots().await.unwrap().contains(&name));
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
    c.delete_root(&container).await.unwrap();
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

    c.delete_root(&container).await.unwrap();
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

fn link_for(secs: u64) -> LinkRequest {
    LinkRequest { lifetime: Duration::from_secs(secs), organization: false }
}

#[tokio::test]
#[ignore]
async fn share_link_reads_one_file_until_it_expires() {
    let c = client();
    let container = fresh_container(&c).await;
    let name = "dir one/é & #1+%.txt";
    put(&c, &container, name, b"shared").await;
    put(&c, &container, "other.txt", b"private").await;

    let link = ops::share_link(&c, &container, name, &link_for(3600)).await.unwrap();
    let rsp = reqwest::get(&link.url).await.unwrap();
    assert_eq!(rsp.status(), 200, "{}", rsp.text().await.unwrap());
    assert_eq!(reqwest::get(&link.url).await.unwrap().text().await.unwrap(), "shared");

    // Only that file, and only to read.
    let mut other = url::Url::parse(&link.url).unwrap();
    other.set_path(&format!("/devstoreaccount1/{container}/other.txt"));
    assert_eq!(reqwest::get(other).await.unwrap().status(), 403);
    assert_eq!(reqwest::Client::new().delete(&link.url).send().await.unwrap().status(), 403);

    let short = ops::share_link(&c, &container, name, &link_for(2)).await.unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(reqwest::get(&short.url).await.unwrap().status(), 403);

    assert!(matches!(ops::share_link(&c, &container, "dir one/", &link_for(60)).await, Err(OpError::Invalid(_))));
    c.delete_root(&container).await.unwrap();
}

#[tokio::test]
#[ignore]
async fn tier_is_set_on_files_and_whole_folders() {
    let c = client();
    let container = fresh_container(&c).await;
    for name in ["a.txt", "dir/b.txt", "dir/deep/c.txt", "kept.txt"] {
        put(&c, &container, name, b"x").await;
    }
    let r = ops::set_tier(&c, &container, &["a.txt".into()], &["dir/".into()], "Cool").await.unwrap();
    assert_eq!((r.succeeded, r.failed.len()), (3, 0), "{:?}", r.failed);
    for name in ["a.txt", "dir/b.txt", "dir/deep/c.txt"] {
        assert_eq!(c.properties(&container, name).await.unwrap().access_tier.as_deref(), Some("Cool"), "{name}");
    }
    assert_eq!(c.properties(&container, "kept.txt").await.unwrap().access_tier.as_deref(), Some("Hot"));
    assert!(matches!(ops::set_tier(&c, &container, &["a.txt".into()], &[], "Tepid").await, Err(OpError::Invalid(_))));
    c.delete_root(&container).await.unwrap();
}

/// The emulator has snapshots but no versioning, so the content replaced by
/// a restore must be kept as a snapshot.
#[tokio::test]
#[ignore]
async fn earlier_content_is_listed_saved_and_restored_without_loss() {
    let c = client();
    let container = fresh_container(&c).await;
    put(&c, &container, "a.txt", b"first").await;
    let blob = c.service.blob_container_client(&container).blob_client("a.txt");
    blob.create_snapshot(None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    put(&c, &container, "a.txt", b"second!").await;
    put(&c, &container, "a.txt.bak", b"another file").await;

    let versions = c.list_versions(&container, "a.txt").await.unwrap();
    let seen: Vec<_> = versions.iter().map(|v| (v.current, v.snapshot, v.size)).collect();
    assert_eq!(seen, [(true, false, Some(7)), (false, true, Some(5))]);

    let dest = std::env::temp_dir().join(format!("abc-version-{}", new_account_id()));
    let old = &versions[1].id;
    download_version(&c, &container, "a.txt", old, &dest, Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"first");
    std::fs::remove_file(&dest).unwrap();

    c.restore_version(&container, "a.txt", old).await.unwrap();
    assert_eq!(read_start(&c, &container, "a.txt", 100).await.unwrap(), b"first");
    let after = c.list_versions(&container, "a.txt").await.unwrap();
    assert_eq!(after.iter().map(|v| v.size).collect::<Vec<_>>(), [Some(5), Some(7), Some(5)], "the replaced content is kept");
    assert!(c.restore_version(&container, "a.txt", &after[0].id).await.is_err(), "the current one can't be restored");
    c.delete(&container, "a.txt").await.unwrap();
    c.delete_root(&container).await.unwrap();
}

/// Real connections cut again and again: both directions go on where they
/// were, and nothing is sent twice that need not be.
#[tokio::test]
#[ignore]
async fn transfers_survive_cut_connections() {
    const MIB: u64 = 1024 * 1024;
    let direct = client();
    let container = fresh_container(&direct).await;
    let dir = std::env::temp_dir().join(format!("abc-cut-{}", new_account_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (path, dest) = (dir.join("big.bin"), dir.join("back.bin"));
    let mut data = vec![0u8; 100 * MIB as usize + 7];
    getrandom::fill(&mut data).unwrap();
    std::fs::write(&path, &data).unwrap();
    let cancel = CancelToken::new();

    let proxy = FlakyProxy::start("127.0.0.1:10000", 45 * MIB as i64, 2).await;
    let c = through(&proxy);
    resume_upload(&c, &container, "big.bin", &path, &Checkpoint::default(), Arc::new(|_| {}), &cancel).await.unwrap();
    assert_eq!(proxy.cuts_made.load(Ordering::SeqCst), 2);
    let sent = proxy.passed.load(Ordering::SeqCst);
    assert!(sent < 175 * MIB, "sent {} MiB", sent / MIB); // up to 4 pieces of 8 MiB are lost per cut

    let proxy = FlakyProxy::start("127.0.0.1:10000", 45 * MIB as i64, 2).await;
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
    direct.delete_root(&container).await.unwrap();
}

#[tokio::test]
#[ignore]
async fn details_change_only_what_is_asked() {
    use azure_blob_core::storage::{DetailsChange, Headers};
    let c = client();
    let container = fresh_container(&c).await;
    put(&c, &container, "d/a.txt", b"hello").await;
    put(&c, &container, "d/b.txt", b"there").await;
    let md5 = c.properties(&container, "d/a.txt").await.unwrap().content_md5;
    assert!(md5.is_some());

    let one = |k: &str, v: Option<&str>| [(k.to_string(), v.map(str::to_owned))].into();
    let change = DetailsChange {
        headers: Headers { content_type: Some("text/markdown".into()), cache_control: Some("max-age=60".into()), ..Default::default() },
        metadata: one("Project", Some("Apollo 11")),
        tags: one("state", Some("draft")),
    };
    let r = ops::set_details(&c, &container, &[], &["d/".into()], change).await.unwrap();
    assert_eq!((r.succeeded, r.failed.len()), (2, 0), "{:?}", r.failed);

    // Another round: the rest stays, and an empty header goes.
    let change = DetailsChange {
        headers: Headers { cache_control: Some(String::new()), ..Default::default() },
        metadata: one("owner", Some("me")),
        tags: one("team", Some("red")),
    };
    ops::set_details(&c, &container, &["d/a.txt".into()], &[], change).await.unwrap();
    let d = c.details(&container, "d/a.txt").await.unwrap();
    assert_eq!(d.headers, Headers { content_type: Some("text/markdown".into()), ..Default::default() });
    assert_eq!(d.metadata.into_iter().collect::<Vec<_>>(), [("owner".into(), "me".into()), ("project".into(), "Apollo 11".to_string())]);
    assert_eq!(d.tags.unwrap().into_iter().collect::<Vec<_>>(), [("state".into(), "draft".into()), ("team".into(), "red".to_string())]);
    assert_eq!(c.properties(&container, "d/a.txt").await.unwrap().content_md5, md5, "the checksum survives");

    let change = DetailsChange { metadata: one("project", None), tags: one("state", None), ..Default::default() };
    ops::set_details(&c, &container, &["d/a.txt".into(), "d/b.txt".into()], &[], change).await.unwrap();
    let d = c.details(&container, "d/b.txt").await.unwrap();
    assert_eq!((d.metadata.len(), d.tags.unwrap().len()), (0, 0));
    assert_eq!(d.headers.cache_control.as_deref(), Some("max-age=60"));
    c.delete_root(&container).await.unwrap();
}

#[tokio::test]
#[ignore]
async fn many_are_renamed_at_once() {
    use azure_blob_core::rename::{rename_many, NewName};
    let c = client();
    let container = fresh_container(&c).await;
    for n in ["1", "2", "f/x", "f/s/y", "taken"] {
        put(&c, &container, n, n.as_bytes()).await;
    }
    let to = |from: &str, name: &str| NewName { from: from.into(), name: name.into() };
    let e = rename_many(&c, &container, vec![to("1", "9"), to("2", "taken")]).await.unwrap_err();
    assert!(e.to_string().contains("taken"));
    let r = rename_many(&c, &container, vec![to("1", "2"), to("2", "1"), to("f/", "g")]).await.unwrap();
    assert_eq!((r.succeeded, r.failed.len()), (3, 0), "{:?}", r.failed);
    assert_eq!(names(&c, &container, "").await, (vec!["g/".to_string()], vec!["1".into(), "2".into(), "taken".into()]));
    assert_eq!(names(&c, &container, "g/").await, (vec!["g/s/".to_string()], vec!["g/x".into()]));
    assert_eq!(read_start(&c, &container, "1", 9).await.unwrap(), b"2"[..]);
    c.delete_root(&container).await.unwrap();
}

#[tokio::test]
#[ignore]
async fn usage_adds_up_a_container_and_a_folder() {
    let c = client();
    let container = fresh_container(&c).await;
    for (name, size) in [("a.TXT", 10), ("pics/1.jpg", 300), ("pics/old/2.jpg", 200), ("docs/x.txt", 50)] {
        put(&c, &container, name, &vec![b'x'; size]).await;
    }
    ops::set_tier(&c, &container, &["docs/x.txt".into()], &[], "Cool").await.unwrap();
    let brief = |g: &Groups| g.list.iter().map(|g| (g.name.clone(), g.total.bytes)).collect::<Vec<_>>();
    let of = |list: &[(&str, u64)]| list.iter().map(|(n, b)| (n.to_string(), *b)).collect::<Vec<_>>();

    let heard = std::sync::Mutex::new(Total::default());
    let found = |t: Total| *heard.lock().unwrap() = t;
    let all = usage(&c, &container, "", &found, &CancelToken::new()).await.unwrap();
    assert!(all.complete);
    assert_eq!(all.total, Total { files: 4, bytes: 560 });
    assert_eq!(*heard.lock().unwrap(), all.total);
    assert_eq!(brief(&all.folders), of(&[("pics", 500), ("docs", 50), ("", 10)]));
    assert_eq!(brief(&all.types), of(&[("jpg", 500), ("txt", 60)]));
    assert_eq!(brief(&all.tiers), of(&[("Hot", 510), ("Cool", 50)]));
    assert_eq!(all.largest[0].name, "pics/1.jpg");

    let pics = usage(&c, &container, "pics/", &|_| {}, &CancelToken::new()).await.unwrap();
    assert_eq!(brief(&pics.folders), of(&[("", 300), ("old", 200)]));

    let stopped = CancelToken::new();
    stopped.cancel();
    assert!(!usage(&c, &container, "", &|_| {}, &stopped).await.unwrap().complete);
    c.delete_root(&container).await.unwrap();
}

/// Sync up, change things on both sides, sync up again, then down elsewhere.
#[tokio::test]
#[ignore]
async fn one_way_sync() {
    let c = client();
    let container = fresh_container(&c).await;
    let top = std::env::temp_dir().join(format!("abc-sync-{}", new_account_id()));
    let (dir, other) = (top.join("here"), top.join("other"));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    for (name, text) in [("a.txt", "one"), ("sub/b & ü.txt", "two"), ("c.txt", "three")] {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let check = async |dir: &std::path::Path, way: Direction| -> Plan {
        let remote = Folder { storage: &c, container: &container, prefix: "backup/" };
        plan(dir.to_path_buf(), remote, way, &|_| {}, &CancelToken::new()).await.unwrap().unwrap()
    };
    let kinds = |p: &Plan| p.steps.iter().map(|s| (s.difference.kind, s.difference.path.clone())).collect::<Vec<_>>();
    let run = async |p: &Plan, way: Direction| {
        for s in p.steps.iter().filter(|s| s.difference.kind != Kind::Conflict) {
            let Some(i) = &s.item else { continue };
            let (local, point, none) = (std::path::Path::new(&i.local_path), Checkpoint::default(), CancelToken::new());
            let quiet: ReportFn = Arc::new(|_: Progress| {});
            match way {
                Direction::Up => resume_upload(&c, &container, &i.blob_name, local, &point, quiet, &none).await.unwrap(),
                Direction::Down => resume_download(&c, &container, &i.blob_name, None, local, &point, quiet, &none).await.unwrap(),
            };
        }
    };
    // The service's dates are whole seconds.
    let pause = || tokio::time::sleep(Duration::from_millis(1100));

    pause().await;
    let p = check(&dir, Direction::Up).await;
    assert_eq!((p.steps.len(), p.same), (3, 0));
    run(&p, Direction::Up).await;
    let p = check(&dir, Direction::Up).await;
    assert_eq!((kinds(&p), p.same), (vec![], 3), "nothing to do the second time");

    pause().await;
    std::fs::write(dir.join("a.txt"), "ONE").unwrap(); // same size
    std::fs::write(dir.join("sub/b & ü.txt"), "two and more").unwrap();
    std::fs::remove_file(dir.join("c.txt")).unwrap();
    put(&c, &container, "backup/theirs.txt", b"x").await;
    let p = check(&dir, Direction::Up).await;
    let expected = [(Kind::Size, "sub/b & ü.txt"), (Kind::Newer, "a.txt"), (Kind::Extra, "c.txt"), (Kind::Extra, "theirs.txt")];
    assert_eq!(kinds(&p), expected.map(|(k, n)| (k, n.to_string())));
    pause().await;
    run(&p, Direction::Up).await;
    assert_eq!(read_start(&c, &container, "backup/a.txt", 10).await.unwrap(), b"ONE");
    assert_eq!(names(&c, &container, "backup/").await.1.len(), 3, "nothing was deleted");

    pause().await;
    let p = check(&other, Direction::Down).await;
    assert_eq!(p.steps.len(), 4);
    run(&p, Direction::Down).await;
    assert_eq!(std::fs::read(other.join("sub").join("b & ü.txt")).unwrap(), b"two and more");
    assert_eq!(check(&other, Direction::Down).await.same, 4);

    // Changed here since: not to be replaced by the older one there.
    std::fs::write(other.join("c.txt"), "my own version").unwrap();
    assert_eq!(kinds(&check(&other, Direction::Down).await), [(Kind::Conflict, "c.txt".to_string())]);

    let stopped = CancelToken::new();
    stopped.cancel();
    let remote = Folder { storage: &c, container: &container, prefix: "" };
    assert!(plan(dir, remote, Direction::Up, &|_| {}, &stopped).await.unwrap().is_none());
    let missing = Folder { storage: &c, container: &container, prefix: "" };
    assert!(plan(top.join("no"), missing, Direction::Down, &|_| {}, &CancelToken::new()).await.is_err());
    c.delete_root(&container).await.unwrap();
    std::fs::remove_dir_all(top).unwrap();
}
