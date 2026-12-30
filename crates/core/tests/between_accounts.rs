//! Copying between accounts, search and previews, against an in-memory
//! backend; and (ignored by default) between Azurite and an S3 test server,
//! started as described in `azurite.rs` and `s3.rs`.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use async_trait::async_trait;
use azure_blob_core::{
    accounts::new_account_id,
    client_from_conn_string,
    compare::{compare, Folder, Kind},
    ops::PasteMode,
    search::search_page,
    storage::{
        BlobEntry, BlobProperties, CancelToken, ContinueFrom, Download, ErrorKind, ListPage, ProgressFn, Result, SessionSlot,
        StorageError,        TransferError,
    },
    transfers::{
        between::{copy_between, plan_between, Copied, Side},
        read_start, Progress, ReportFn,
    },
    ConnectionString, Storage,
};
use bytes::Bytes;
use futures::StreamExt;

/// Files in memory: name -> (content, version). The container is ignored.
#[derive(Default)]
struct Mem {
    id: &'static str,
    files: Mutex<BTreeMap<String, (Vec<u8>, i64)>>,
    clock: AtomicU64,
    ignores_case: bool,
    real_folders: bool,
    /// Store one byte less than was uploaded.
    truncates: bool,
    /// Change every file as it is read.
    changes_on_read: AtomicBool,
}

impl Mem {
    fn with(id: &'static str, names: &[&str]) -> Self {
        let m = Self { id, ..Self::default() };
        for n in names {
            m.write(n, n.as_bytes());
        }
        m
    }
    fn write(&self, name: &str, data: &[u8]) {
        let v = self.clock.fetch_add(1, Ordering::SeqCst) as i64;
        self.files.lock().unwrap().insert(name.into(), (data.to_vec(), v));
    }
    fn names(&self) -> Vec<String> {
        self.files.lock().unwrap().keys().cloned().collect()
    }
    fn side(&self) -> Side<'_> {
        Side { storage: self, container: "c" }
    }
}

#[async_trait]
impl Storage for Mem {
    async fn list_roots(&self) -> Result<Vec<String>> {
        Ok(vec!["c".into()])
    }
    async fn create_root(&self, _: &str) -> Result<()> {
        unimplemented!()
    }
    async fn delete_root(&self, _: &str) -> Result<()> {
        unimplemented!()
    }
    async fn list_folder(&self, _: &str, _: &str, _: Option<&str>, _: u32, _: bool) -> Result<ListPage> {
        unimplemented!()
    }
    /// Two names a page.
    async fn list_flat_page(&self, _: &str, prefix: &str, _: bool, marker: Option<&str>, _: Option<u32>) -> Result<ListPage> {
        let files = self.files.lock().unwrap();
        let mut left = files.iter().filter(|(n, _)| n.starts_with(prefix) && marker.is_none_or(|m| n.as_str() > m));
        let blobs: Vec<BlobEntry> = left
            .by_ref()
            .take(2)
            .map(|(n, (d, v))| BlobEntry {
                name: n.clone(),
                size: d.len() as u64,
                last_modified_ms: Some(*v),
                content_type: None,
                access_tier: None,
                deleted: false,
                remaining_retention_days: None,
                is_directory: false,
            })
            .collect();
        let next_marker = left.next().and(blobs.last().map(|b| b.name.clone()));
        Ok(ListPage { folders: vec![], blobs, next_marker })
    }
    fn ignores_case(&self) -> bool {
        self.ignores_case
    }
    async fn has_real_folders(&self, _: &str) -> Result<bool> {
        Ok(self.real_folders)
    }
    async fn exists(&self, _: &str, name: &str) -> Result<bool> {
        let same = |n: &String| if self.ignores_case { n.to_lowercase() == name.to_lowercase() } else { n == name };
        Ok(self.files.lock().unwrap().keys().any(same))
    }
    async fn properties(&self, _: &str, name: &str) -> Result<BlobProperties> {
        let files = self.files.lock().unwrap();
        let (d, v) = files.get(name).ok_or_else(|| StorageError::new(ErrorKind::NotFound, "not found"))?;
        Ok(BlobProperties {
            name: name.into(),
            url: format!("mem://{}/{name}", self.id),
            size: Some(d.len() as u64),
            content_type: None,
            content_encoding: None,
            content_language: None,
            content_disposition: None,
            cache_control: None,
            content_md5: None,
            etag: Some(v.to_string()),
            created_ms: None,
            last_modified_ms: Some(*v),
            blob_type: None,
            access_tier: None,
            access_tier_inferred: None,
            archive_status: None,
            lease_state: None,
            lease_status: None,
            server_encrypted: None,
            version_id: None,
            metadata: BTreeMap::new(),
        })
    }
    async fn delete(&self, _: &str, name: &str) -> Result<()> {
        self.files.lock().unwrap().remove(name);
        Ok(())
    }
    async fn copy(&self, _: &str, _: &str, _: &str, _: &str) -> Result<()> {
        unimplemented!()
    }
    async fn create_empty_file(&self, _: &str, _: &str) -> Result<()> {
        unimplemented!()
    }
    async fn upload(
        &self,
        _: &str,
        name: &str,
        path: &Path,
        _: &SessionSlot,
        progress: ProgressFn,
        _: &CancelToken,
    ) -> std::result::Result<u64, TransferError> {
        let data = std::fs::read(path).unwrap();
        progress(data.len() as u64);
        self.write(name, &data[..data.len() - usize::from(self.truncates)]);
        Ok(data.len() as u64)
    }
    async fn download_from(&self, _: &str, name: &str, _: Option<&ContinueFrom>) -> Result<Download> {
        let data = self.files.lock().unwrap().get(name).ok_or_else(|| StorageError::new(ErrorKind::NotFound, "not found"))?.0.clone();
        if self.changes_on_read.load(Ordering::SeqCst) {
            self.write(name, b"new");
        }
        let chunks: Vec<Result<Bytes>> = data.chunks(3).map(|c| Ok(Bytes::copy_from_slice(c))).collect();
        Ok(Download { body: futures::stream::iter(chunks).boxed(), start: 0, size: None, etag: None })
    }
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let d = std::env::temp_dir().join(format!("abc-between-{}", new_account_id()));
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
    fn is_empty(&self) -> bool {
        std::fs::read_dir(&self.0).unwrap().next().is_none()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn transfer(src: &Mem, from: &str, dest: &Mem, to: &str, mode: PasteMode) -> std::result::Result<Copied, TransferError> {
    let t = Temp::new();
    let r = copy_between(src.side(), from, dest.side(), to, mode, &t.0, Arc::new(|_| {}), &CancelToken::new()).await;
    assert!(t.is_empty(), "no temporary files left");
    r
}

#[tokio::test]
async fn plans_files_and_folders_below_the_destination() {
    let src = Mem::with("a", &["x/one.txt", "x/sub/two.txt", "x/sub/deep/three.txt", "x/sub/.keep", "x/subway.txt"]);
    src.write("x/sub/.keep", b"");
    let dest = Mem::with("b", &["in/sub/two.txt"]);
    let plan = |real| {
        let (src, dest) = (&src, &dest);
        async move {
            let real_dest = Mem { real_folders: real, ..Mem::with("b", &["in/sub/two.txt"]) };
            let side = if real { real_dest.side() } else { dest.side() };
            let items = plan_between(src.side(), vec![("x/one.txt".into(), 9)], &["x/sub/".into()], side, "in/").await.unwrap();
            items.into_iter().map(|i| (i.from, i.to, i.exists)).collect::<Vec<_>>()
        }
    };
    let it = |f: &str, t: &str, e| (f.to_string(), t.to_string(), e);
    let files = [
        it("x/one.txt", "in/one.txt", false),
        it("x/sub/deep/three.txt", "in/sub/deep/three.txt", false),
        it("x/sub/two.txt", "in/sub/two.txt", true),
    ];
    let mut with_keep = files.to_vec();
    with_keep.insert(1, it("x/sub/.keep", "in/sub/.keep", false));
    assert_eq!(plan(false).await, with_keep);
    assert_eq!(plan(true).await, files, "real folders need no placeholder");

    let empty = plan_between(src.side(), vec![], &["nothing/".into()], dest.side(), "").await;
    assert!(empty.is_err());
}

#[tokio::test]
async fn names_differing_in_case_are_caught_where_they_are_the_same() {
    let src = Mem::with("a", &["d/A.txt", "d/a.txt", "B.txt"]);
    let dest = Mem { ignores_case: true, ..Mem::with("b", &["b.TXT"]) };
    let clash = plan_between(src.side(), vec![], &["d/".into()], dest.side(), "").await.unwrap_err();
    assert!(clash.to_string().contains("upper and lower case"), "{clash}");
    let plan = plan_between(src.side(), vec![("B.txt".into(), 5)], &[], dest.side(), "").await.unwrap();
    assert!(plan[0].exists, "b.TXT would be overwritten");
}

#[tokio::test]
async fn copy_keeps_and_move_removes_the_original() {
    let (src, dest) = (Mem::with("a", &["one.txt", "two.txt", "empty"]), Mem::default());
    src.write("empty", b"");
    let done = |bytes| Copied { bytes, kept_original: None };
    assert_eq!(transfer(&src, "one.txt", &dest, "d/1.txt", PasteMode::Copy).await.unwrap(), done(7));
    assert_eq!(transfer(&src, "two.txt", &dest, "d/2.txt", PasteMode::Move).await.unwrap(), done(7));
    assert_eq!(transfer(&src, "empty", &dest, "d/0", PasteMode::Move).await.unwrap(), done(0));
    assert_eq!(src.names(), ["one.txt"]);
    assert_eq!(dest.names(), ["d/0", "d/1.txt", "d/2.txt"]);
    assert_eq!(read_start(&dest, "c", "d/2.txt", 100).await.unwrap(), b"two.txt");
}

#[tokio::test]
async fn a_move_never_deletes_an_original_it_cannot_vouch_for() {
    let kept = |r: std::result::Result<Copied, TransferError>| r.unwrap().kept_original.expect("original kept");

    let src = Mem::with("a", &["f"]);
    let cuts = Mem { truncates: true, ..Mem::default() };
    assert!(kept(transfer(&src, "f", &cuts, "f", PasteMode::Move).await).contains("different size"));

    src.changes_on_read.store(true, Ordering::SeqCst);
    assert!(kept(transfer(&src, "f", &Mem::with("b", &[]), "f", PasteMode::Move).await).contains("changed"));
    assert_eq!(src.names(), ["f"]);

    // The same storage added twice.
    let same = Mem::with("a", &["f"]);
    assert!(kept(transfer(&same, "f", &same, "f", PasteMode::Move).await).contains("same file"));
    assert_eq!(same.names(), ["f"]);
}

#[tokio::test]
async fn failure_and_cancel_leave_the_original() {
    let (src, dest) = (Mem::with("a", &["f"]), Mem::default());
    assert!(transfer(&src, "missing", &dest, "x", PasteMode::Move).await.is_err());

    let t = Temp::new();
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    let r = copy_between(src.side(), "f", dest.side(), "f", PasteMode::Move, &t.0, Arc::new(move |_| stop.cancel()), &cancel).await;
    // One small chunk: the download completes, and then either half notices.
    assert!(matches!(r, Err(TransferError::Cancelled)) || r.unwrap().kept_original.is_some());
    assert!(t.is_empty());
    assert_eq!(src.names(), ["f"]);
}

#[tokio::test]
async fn search_goes_through_every_page() {
    let s = Mem::with("a", &["a/report.pdf", "b/x.txt", "b/y/Report 2.pdf", "c", "reports/none.txt"]);
    let search = |prefix: &'static str, q: &'static str| {
        let s = &s;
        async move {
            let (mut found, mut scanned, mut marker) = (vec![], 0, None);
            loop {
                let p = search_page(s, "c", prefix, q, marker.as_deref()).await.unwrap();
                found.extend(p.matches.into_iter().map(|b| b.name));
                scanned += p.scanned;
                marker = p.next_marker;
                if marker.is_none() {
                    return (found, scanned);
                }
            }
        }
    };
    assert_eq!(search("", "report").await, (vec!["a/report.pdf".into(), "b/y/Report 2.pdf".into()], 5));
    assert_eq!(search("b/", "report").await, (vec!["b/y/Report 2.pdf".into()], 2));
    assert_eq!(search("b/", "y/*.pdf").await.0, ["b/y/Report 2.pdf"]);
}

#[tokio::test]
async fn previews_read_no_more_than_asked() {
    let s = Mem::with("a", &["0123456789"]);
    assert_eq!(read_start(&s, "c", "0123456789", 4).await.unwrap(), b"0123");
    assert_eq!(read_start(&s, "c", "0123456789", 400).await.unwrap(), b"0123456789");
}

// ---------- real servers ----------

#[tokio::test]
#[ignore = "needs Azurite and an S3 test server"]
async fn azure_to_s3_and_back() {
    use azure_blob_core::backends::s3::{S3Client, S3Config};
    let azure = client_from_conn_string(&ConnectionString::parse("UseDevelopmentStorage=true").unwrap()).unwrap();
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
    let s3 = S3Client::new(&S3Config {
        access_key_id: env("S3_TEST_KEY", "test"),
        secret_access_key: env("S3_TEST_SECRET", "test"),
        region: "us-east-1".into(),
        endpoint: Some(env("S3_TEST_ENDPOINT", "http://127.0.0.1:5566")),
        bucket: None,
    })
    .unwrap();
    let root = format!("t{}", new_account_id());
    azure.create_root(&root).await.unwrap();
    s3.create_root(&root).await.unwrap();
    let (a, s) = (Side { storage: &azure, container: &root }, Side { storage: &s3, container: &root });

    let t = Temp::new();
    // Over one part / block, so both multipart paths run.
    let mut data = vec![0u8; 9 * 1024 * 1024 + 7];
    getrandom::fill(&mut data).unwrap();
    let local = t.0.join("big photo.jpg");
    std::fs::write(&local, &data).unwrap();
    let quiet: ProgressFn = Arc::new(|_| {});
    let cancel = CancelToken::new();
    azure.upload_file(&root, "in/ü/big photo.jpg", &local, quiet, &cancel).await.unwrap();
    std::fs::remove_file(&local).unwrap();

    let plan = plan_between(a, vec![], &["in/".into()], s, "out/").await.unwrap();
    assert_eq!((plan.len(), plan[0].to.as_str(), plan[0].exists), (1, "out/in/ü/big photo.jpg", false));
    let counted = Arc::new(AtomicU64::new(0));
    let c = counted.clone();
    let progress: ReportFn = Arc::new(move |p| {
        if let Progress::Done(n) = p {
            c.fetch_max(n, Ordering::Relaxed);
        }
    });
    let done = Copied { bytes: data.len() as u64, kept_original: None };
    assert_eq!(copy_between(a, &plan[0].from, s, &plan[0].to, PasteMode::Move, &t.0, progress, &cancel).await.unwrap(), done);
    assert_eq!(counted.load(Ordering::Relaxed), data.len() as u64);
    assert!(!azure.exists(&root, &plan[0].from).await.unwrap(), "moved");
    assert_eq!(s3.properties(&root, &plan[0].to).await.unwrap().content_type.as_deref(), Some("image/jpeg"));

    let found = search_page(&s3, &root, "", "*PHOTO*", None).await.unwrap();
    assert_eq!(found.matches.len(), 1);
    assert_eq!(copy_between(s, &plan[0].to, a, "back.jpg", PasteMode::Copy, &t.0, Arc::new(|_| {}), &cancel).await.unwrap(), done);
    assert!(read_start(&azure, &root, "back.jpg", usize::MAX).await.unwrap() == data);
    assert!(plan_between(s, vec![(plan[0].to.clone(), 1)], &[], a, "").await.is_ok());

    // S3 gives equal contents equal ETags; the address still tells it is the same file.
    let onto_itself = copy_between(s, &plan[0].to, s, &plan[0].to, PasteMode::Move, &t.0, Arc::new(|_| {}), &cancel).await.unwrap();
    assert!(onto_itself.kept_original.is_some());
    assert!(s3.exists(&root, &plan[0].to).await.unwrap());

    azure.delete_root(&root).await.unwrap();
    s3.delete(&root, &plan[0].to).await.unwrap();
    s3.delete_root(&root).await.unwrap();
    assert!(t.is_empty());
}

#[tokio::test]
async fn folders_are_compared_whole() {
    let a = Mem::with("a", &["x/1", "x/2", "x/sub/3", "x/.keep/no", "other"]);
    let b = Mem::with("b", &["y/2", "y/sub/3", "y/sub/4"]);
    a.files.lock().unwrap().insert("x/empty/.keep".into(), (vec![], 0));
    b.write("y/1", b"longer");
    let folder = |s, prefix| Folder { storage: s, container: "c", prefix };
    let (from, to) = (folder(&a as &dyn Storage, "x/"), folder(&b as &dyn Storage, "y/"));
    let found = AtomicU64::new(0);
    let count = |n: usize| found.store(n as u64, Ordering::SeqCst);
    let c = compare(from, to, false, &count, &CancelToken::new()).await.unwrap().unwrap();
    let got: Vec<_> = c.differences.iter().map(|d| (d.kind, d.path.as_str())).collect();
    assert_eq!(got[..2], [(Kind::Missing, ".keep/no"), (Kind::Size, "1")]);
    assert_eq!(got.last(), Some(&(Kind::Extra, "sub/4")));
    assert_eq!(found.load(Ordering::SeqCst), 8);

    let stopped = CancelToken::new();
    stopped.cancel();
    assert_eq!(compare(from, to, false, &|_| {}, &stopped).await.unwrap(), None);
    for (x, y) in [("x/", "x/"), ("", "x/"), ("x/sub/", "x/")] {
        assert!(compare(folder(&a, x), folder(&a, y), true, &|_| {}, &CancelToken::new()).await.is_err());
    }
    assert!(compare(folder(&a, "x/"), folder(&b, "x/"), false, &|_| {}, &CancelToken::new()).await.is_ok());
}
