//! The disks of this computer as a storage: browsing them, and planning
//! copies between them and an account.

use std::path::{Path, PathBuf};

use azure_blob_core::{
    accounts::new_account_id,
    backends::local::LocalDisk,
    folder_stats,
    ops::PasteMode,
    search::search_page,
    storage::{CancelToken, ContinueFrom},
    transfers::{
        between::{plan_between, route, BetweenItem, Route, Side},
        plan::TransferItem,
        read_start, resume_download, Checkpoint,
    },
    ErrorKind, Storage,
};

struct Temp(PathBuf);

impl Temp {
    fn with(files: &[&str]) -> Self {
        let t = Self(std::env::temp_dir().join(format!("abc-local-{}", new_account_id())));
        std::fs::create_dir_all(&t.0).unwrap();
        for f in files {
            t.write(f, f);
        }
        t
    }
    fn write(&self, name: &str, text: &str) {
        let p = self.0.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn disk(&self) -> LocalDisk {
        LocalDisk::new(vec![("Home".into(), self.0.clone())], false)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn home(s: &dyn Storage) -> Side<'_> {
    Side { storage: s, container: "Home" }
}

/// A service with nothing in it, which is never asked for more than that.
async fn cloud() -> (wiremock::MockServer, impl Storage) {
    let server = wiremock::MockServer::start().await;
    let account = wiremock::ResponseTemplate::new(200).insert_header("x-ms-is-hns-enabled", "false");
    wiremock::Mock::given(wiremock::matchers::query_param("restype", "account")).respond_with(account).mount(&server).await;
    wiremock::Mock::given(wiremock::matchers::any()).respond_with(wiremock::ResponseTemplate::new(404).insert_header("x-ms-error-code", "BlobNotFound")).mount(&server).await;
    let cs = format!("AccountName=acct;AccountKey=a2V5;BlobEndpoint={}/acct", server.uri());
    let client = azure_blob_core::client_from_conn_string(&azure_blob_core::ConnectionString::parse(&cs).unwrap()).unwrap();
    (server, client)
}

#[tokio::test]
async fn a_folder_is_listed_in_pages_folders_first() {
    let t = Temp::with(&["b.txt", "A.txt", "c.txt", "z/1", "Docs/x/2", ".secret", ".git/config"]);
    let d = t.disk();
    let (mut folders, mut files, mut marker) = (vec![], vec![], None);
    loop {
        let p = d.list_folder("Home", "", marker.as_deref(), 2, false).await.unwrap();
        assert!(p.folders.len() + p.blobs.len() <= 2);
        folders.extend(p.folders);
        files.extend(p.blobs.into_iter().map(|b| b.name));
        marker = p.next_marker;
        if marker.is_none() {
            break;
        }
    }
    assert_eq!(folders, ["Docs/", "z/"]);
    assert_eq!(files, ["A.txt", "b.txt", "c.txt"], "hidden items are left out");
    let p = d.list_folder("Home", "Docs/x/", None, 100, false).await.unwrap();
    assert_eq!((p.blobs[0].name.as_str(), p.blobs[0].size), ("Docs/x/2", 8));
    assert!(p.blobs[0].last_modified_ms.is_some());
    assert_eq!(d.list_folder("Home", "gone/", None, 100, false).await.unwrap_err().kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn a_walk_goes_on_after_any_file() {
    // "a.b" sorts between "a" and "a/": the order must be the same each time.
    let t = Temp::with(&["a/1", "a/2/x", "a/2/y", "a/3", "a.b/1", "b", "c/d/e/f", ".hidden", "a/.DS_Store", "a/x.0a1b2c.part"]);
    std::fs::create_dir_all(t.0.join("empty/er")).unwrap();
    let d = t.disk();
    let all: Vec<String> = d.list_flat_page("Home", "", false, None, None).await.unwrap().blobs.into_iter().map(|b| b.name).collect();
    assert_eq!(all, [".hidden", "a/1", "a/2/x", "a/2/y", "a/3", "a.b/1", "b", "c/d/e/f"]);
    for size in 1..=all.len() as u32 + 1 {
        let (mut seen, mut marker) = (Vec::new(), None::<String>);
        loop {
            let p = d.list_flat_page("Home", "", false, marker.as_deref(), Some(size)).await.unwrap();
            seen.extend(p.blobs.into_iter().map(|b| b.name));
            marker = p.next_marker;
            if marker.is_none() {
                break;
            }
        }
        assert_eq!(seen, all, "pages of {size}");
    }
    assert_eq!(folder_stats(&d, "Home", "a/", 5).await.unwrap().files, 4);
    let found = search_page(&d, "Home", "a/", "x", None).await.unwrap();
    assert_eq!(found.matches.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["a/2/x"]);
}

#[tokio::test]
async fn names_cannot_lead_out_of_a_folder() {
    let t = Temp::with(&["in/a.txt", "outside.txt"]);
    let d = LocalDisk::new(vec![("In".into(), t.0.join("in"))], false);
    assert_eq!(read_start(&d, "In", "a.txt", 4).await.unwrap(), b"in/a");
    for bad in ["../outside.txt", "x/../../outside.txt", "/etc/passwd", "a//b", "./a.txt", "..", "a\0b"] {
        assert!(d.local_path("In", bad).is_err(), "{bad:?}");
        assert!(read_start(&d, "In", bad, 4).await.is_err(), "{bad:?}");
    }
    assert!(d.list_folder("In", "../", None, 10, false).await.is_err());
    assert_eq!(d.local_path("Other", "").unwrap_err().kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn nothing_can_be_changed() {
    let t = Temp::with(&["a.txt", "dir/b.txt"]);
    let d = t.disk();
    let progress = std::sync::Arc::new(|_| {});
    assert!(d.delete("Home", "a.txt").await.is_err());
    assert!(d.delete_directory("Home", "dir").await.is_err());
    assert!(d.rename_path("Home", "a.txt", "c.txt", true).await.is_err());
    assert!(d.copy("Home", "a.txt", "Home", "dir/b.txt").await.is_err());
    assert!(d.create_empty_file("Home", "a.txt").await.is_err());
    assert!(d.create_directory("Home", "new").await.is_err());
    assert!(d.upload_file("Home", "a.txt", &t.0.join("dir/b.txt"), progress, &CancelToken::new()).await.is_err());
    assert_eq!(std::fs::read_to_string(t.0.join("a.txt")).unwrap(), "a.txt");
    assert_eq!(std::fs::read_to_string(t.0.join("dir/b.txt")).unwrap(), "dir/b.txt");
    assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 2);
}

#[tokio::test]
async fn reading_goes_on_only_in_the_same_file() {
    let t = Temp::with(&[]);
    t.write("a", "0123456789");
    let d = t.disk();
    let first = d.download_from("Home", "a", None).await.unwrap();
    assert_eq!(first.size, Some(10));
    let from = ContinueFrom { offset: 4, etag: first.etag.unwrap() };
    let rest = d.download_from("Home", "a", Some(&from)).await.unwrap();
    assert_eq!(rest.start, 4);
    let dest = t.0.join("copy");
    resume_download(&d, "Home", "a", None, &dest, &Checkpoint::default(), std::sync::Arc::new(|_| {}), &CancelToken::new()).await.unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), b"0123456789");
    t.write("a", "other content");
    assert_eq!(d.download_from("Home", "a", Some(&from)).await.err().unwrap().kind(), ErrorKind::Changed);
    assert!(d.download_from("Home", "", None).await.is_err(), "a folder has no content");
}

#[tokio::test]
async fn copies_to_an_account_are_uploads_of_the_files_themselves() {
    let t = Temp::with(&["top/Pics/a.jpg", "top/Pics/sub/b.jpg", "top/note.txt"]);
    let (d, (_server, cloud)) = (t.disk(), cloud().await);
    let dest = Side { storage: &cloud, container: "c" };
    let plan = plan_between(home(&d), vec![("top/note.txt".into(), 12)], &["top/Pics/".into()], dest, "in/").await.unwrap();
    let names: Vec<_> = plan.iter().map(|i| (i.from.as_str(), i.to.as_str(), i.exists)).collect();
    assert_eq!(
        names,
        [
            ("top/note.txt", "in/note.txt", false),
            ("top/Pics/a.jpg", "in/Pics/a.jpg", false),
            ("top/Pics/sub/b.jpg", "in/Pics/sub/b.jpg", false),
        ]
    );
    let Route::Upload(up) = route(home(&d), dest, plan[2].clone(), PasteMode::Copy).unwrap() else { panic!("not an upload") };
    assert_eq!(up.blob_name, "in/Pics/sub/b.jpg");
    assert_eq!(Path::new(&up.local_path), t.0.join("top/Pics/sub/b.jpg"));
}

#[tokio::test]
async fn copies_to_this_computer_are_downloads_with_safe_names() {
    let t = Temp::with(&["dl/there.txt"]);
    let (d, (_server, cloud)) = (t.disk(), cloud().await);
    let src = Side { storage: &cloud, container: "c" };
    let files = |names: &[&str]| names.iter().map(|n| (n.to_string(), 1)).collect::<Vec<_>>();
    let plan = plan_between(src, files(&["x/there.txt", "x/what?.txt"]), &[], home(&d), "dl/").await.unwrap();
    let names: Vec<_> = plan.iter().map(|i| (i.to.as_str(), i.exists)).collect();
    assert_eq!(names, [("dl/there.txt", true), ("dl/what_.txt", false)]);
    assert_eq!(
        route(src, home(&d), plan[1].clone(), PasteMode::Copy).unwrap(),
        Route::Download(TransferItem {
            blob_name: "x/what?.txt".into(),
            local_path: t.0.join("dl/what_.txt").to_string_lossy().into_owned(),
            size: 1,
            exists: false,
        })
    );
    assert!(plan_between(src, files(&["x/.."]), &[], home(&d), "dl/").await.is_err());
    if d.ignores_case() {
        assert!(plan_between(src, files(&["x/a?", "x/a*"]), &[], home(&d), "dl/").await.is_err(), "both would be a_");
    }
    let item = |to: &str| BetweenItem { from: "a".into(), to: to.into(), size: 1, exists: false };
    assert!(route(src, home(&d), item("../../x"), PasteMode::Copy).is_err());
    assert!(route(src, home(&d), item("ok"), PasteMode::Move).is_err());
    assert!(route(home(&d), src, item("ok"), PasteMode::Move).is_err());
    assert!(route(home(&d), home(&d), item("ok"), PasteMode::Copy).is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn links_pipes_and_shut_folders() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let t = Temp::with(&["real/a.txt", "shut/b.txt", "c.txt"]);
    symlink(t.0.join("real"), t.0.join("link")).unwrap();
    symlink(t.0.join("c.txt"), t.0.join("file-link")).unwrap();
    symlink(t.0.join("nowhere"), t.0.join("broken")).unwrap();
    symlink(&t.0, t.0.join("real/loop")).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(t.0.join("pipe")).status().unwrap().success());
    let d = t.disk();
    let p = d.list_folder("Home", "", None, 100, false).await.unwrap();
    assert_eq!(p.folders, ["link/", "real/", "shut/"]);
    assert_eq!(p.blobs.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["c.txt", "file-link"]);
    assert_eq!(d.list_folder("Home", "link/", None, 100, false).await.unwrap().blobs[0].name, "link/a.txt");
    assert!(d.download_from("Home", "pipe", None).await.is_err());

    let shut = t.0.join("shut");
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    let root = std::fs::read_dir(&shut).is_ok(); // root reads everything
    let walked = d.list_flat_page("Home", "", false, None, None).await.unwrap();
    let (_server, cloud) = cloud().await;
    let dest = Side { storage: &cloud, container: "c" };
    let copy = plan_between(home(&d), vec![], &["shut/".into()], dest, "").await;
    let listed = d.list_folder("Home", "shut/", None, 10, false).await;
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    if !root {
        assert_eq!(walked.blobs.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["c.txt", "real/a.txt"]);
        let e = copy.expect_err("a copy is never silently partial");
        assert!(e.to_string().contains("shut"), "{e}");
        assert!(!listed.unwrap_err().is_auth(), "signing in would not help");
    }
    let e = plan_between(home(&d), vec![], &["link/".into()], dest, "").await.unwrap_err();
    assert!(e.to_string().contains("is a link"), "{e}");
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn drives_of_a_mac() {
    let d = LocalDisk::new(vec![], true);
    let roots = d.list_roots().await.unwrap();
    let start_up = roots.iter().find(|r| d.local_path(r, "").unwrap() == Some("/".into())).expect("the start-up disk");
    let top = d.list_folder(start_up, "", None, 100, false).await.unwrap();
    assert!(top.folders.contains(&"Users/".to_string()));
    assert!(!top.folders.contains(&"etc/".to_string()) && !top.folders.contains(&"usr/".to_string()), "{:?}", top.folders);
}

/// Needs the S3 test server described in `s3.rs`.
#[tokio::test]
#[ignore = "needs an S3 test server"]
async fn files_go_to_s3_and_come_back() {
    use azure_blob_core::{
        backends::s3::{client_from_config, S3Config},
        transfers::resume_upload,
    };
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
    let s3 = client_from_config(&S3Config {
        access_key_id: env("S3_TEST_KEY", "test"),
        secret_access_key: env("S3_TEST_SECRET", "test"),
        region: "us-east-1".into(),
        endpoint: Some(env("S3_TEST_ENDPOINT", "http://127.0.0.1:5566")),
        bucket: None,
    })
    .unwrap();
    let bucket = format!("local-{}", new_account_id());
    s3.create_root(&bucket).await.unwrap();
    let t = Temp::with(&["Pics/sub/é b.txt"]);
    let big: Vec<u8> = (0..20_000_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(t.0.join("Pics/big.bin"), &big).unwrap();
    std::fs::create_dir_all(t.0.join("back")).unwrap();
    let d = t.disk();
    let remote = Side { storage: &*s3, container: &bucket };
    let (quiet, cancel) = (std::sync::Arc::new(|_| {}), CancelToken::new());

    for item in plan_between(home(&d), vec![], &["Pics/".into()], remote, "in/").await.unwrap() {
        let Route::Upload(i) = route(home(&d), remote, item, PasteMode::Copy).unwrap() else { panic!("not an upload") };
        let point = Checkpoint::default();
        resume_upload(&*s3, &bucket, &i.blob_name, Path::new(&i.local_path), &point, quiet.clone(), &cancel).await.unwrap();
    }
    let plan = plan_between(remote, vec![], &["in/Pics/".into()], home(&d), "back/").await.unwrap();
    assert_eq!(plan.len(), 2);
    for item in plan {
        let Route::Download(i) = route(remote, home(&d), item, PasteMode::Copy).unwrap() else { panic!("not a download") };
        let point = Checkpoint::default();
        resume_download(&*s3, &bucket, &i.blob_name, None, Path::new(&i.local_path), &point, quiet.clone(), &cancel).await.unwrap();
    }
    assert!(std::fs::read(t.0.join("back/Pics/big.bin")).unwrap() == big);
    assert_eq!(std::fs::read_to_string(t.0.join("back/Pics/sub/é b.txt")).unwrap(), "Pics/sub/é b.txt");
    assert_eq!(std::fs::read_dir(t.0.join("back/Pics")).unwrap().count(), 2, "no partial files left");
    // Planned again, everything is already there: the user is asked.
    assert!(plan_between(remote, vec![], &["in/Pics/".into()], home(&d), "back/").await.unwrap().iter().all(|i| i.exists));
}
