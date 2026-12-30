//! Transfers that are interrupted, against a backend in memory that can be
//! told to fail. The clock is paused, so waiting takes no time.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use azure_blob_core::{
    accounts::new_account_id,
    storage::{
        BlobProperties, CancelToken, ContinueFrom, Download, ErrorKind, ListPage, ProgressFn, Result, SessionSlot, Storage,
        StorageError, TransferError, UploadSession,
    },
    transfers::{download_blob, resume_download, resume_upload, Checkpoint, Progress, ReportFn, ResumePoint},
};
use bytes::Bytes;
use futures::StreamExt;

/// How one download request goes wrong.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    /// Fails after this many bytes.
    DropAfter(usize),
    /// Ends after this many bytes as if all was well.
    EndAfter(usize),
    /// Sends this many bytes, then nothing more.
    StallAfter(usize),
    /// Not even an answer.
    Offline,
    /// Sends everything from the start although asked for a part.
    IgnoreRange,
}

#[derive(Default)]
struct Server {
    content: Mutex<(Vec<u8>, u32)>,
    faults: Mutex<Vec<Fault>>,
    /// Offsets asked for.
    asked: Mutex<Vec<u64>>,
    /// Unfinished uploads.
    uploads: Mutex<HashMap<String, Vec<u8>>>,
    discarded: Mutex<Vec<String>>,
}

const PIECE: usize = 10;

fn dropped() -> StorageError {
    StorageError::new(ErrorKind::Interrupted, "connection lost")
}

impl Server {
    fn with(data: &[u8], faults: &[Fault]) -> Self {
        let s = Self::default();
        *s.content.lock().unwrap() = (data.to_vec(), 1);
        *s.faults.lock().unwrap() = faults.to_vec();
        s
    }
    fn change(&self, data: &[u8]) {
        let mut c = self.content.lock().unwrap();
        *c = (data.to_vec(), c.1 + 1);
    }
    fn next_fault(&self) -> Option<Fault> {
        let mut f = self.faults.lock().unwrap();
        if f.is_empty() { None } else { Some(f.remove(0)) }
    }
    fn asked(&self) -> Vec<u64> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait]
impl Storage for Server {
    async fn list_roots(&self) -> Result<Vec<String>> {
        unimplemented!()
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
    async fn list_flat_page(&self, _: &str, _: &str, _: bool, _: Option<&str>, _: Option<u32>) -> Result<ListPage> {
        unimplemented!()
    }
    async fn exists(&self, _: &str, _: &str) -> Result<bool> {
        unimplemented!()
    }
    async fn properties(&self, _: &str, _: &str) -> Result<BlobProperties> {
        unimplemented!()
    }
    async fn delete(&self, _: &str, _: &str) -> Result<()> {
        unimplemented!()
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
        _: &str,
        path: &Path,
        slot: &SessionSlot,
        progress: ProgressFn,
        cancel: &CancelToken,
    ) -> std::result::Result<u64, TransferError> {
        let data = std::fs::read(path).unwrap();
        let id = match slot.get() {
            Some(s) => s.id,
            None => {
                let id = new_account_id();
                self.uploads.lock().unwrap().insert(id.clone(), Vec::new());
                slot.set(Some(UploadSession { id: id.clone(), secret: false }));
                id
            }
        };
        let mut at = self.uploads.lock().unwrap()[&id].len();
        self.asked.lock().unwrap().push(at as u64);
        progress(at as u64);
        let fault = self.next_fault();
        while at < data.len() {
            if cancel.is_cancelled() {
                return Err(TransferError::Cancelled);
            }
            if matches!(fault, Some(Fault::DropAfter(n)) if at >= n) {
                return Err(dropped().into());
            }
            let piece = &data[at..data.len().min(at + PIECE)];
            self.uploads.lock().unwrap().get_mut(&id).unwrap().extend_from_slice(piece);
            at += piece.len();
            progress(piece.len() as u64);
        }
        let whole = self.uploads.lock().unwrap().remove(&id).unwrap();
        self.change(&whole);
        Ok(whole.len() as u64)
    }

    async fn discard_upload(&self, _: &str, _: &str, session: &UploadSession) {
        self.uploads.lock().unwrap().remove(&session.id);
        self.discarded.lock().unwrap().push(session.id.clone());
    }

    async fn download_from(&self, _: &str, _: &str, from: Option<&ContinueFrom>) -> Result<Download> {
        let (data, version) = self.content.lock().unwrap().clone();
        let etag = format!("v{version}");
        let mut start = from.map_or(0, |f| f.offset as usize);
        self.asked.lock().unwrap().push(start as u64);
        if from.is_some_and(|f| f.etag != etag) {
            return Err(StorageError::new(ErrorKind::Changed, "changed"));
        }
        let fault = self.next_fault();
        if fault == Some(Fault::IgnoreRange) {
            start = 0;
        }
        let pieces = |upto: usize| {
            let sent = &data[start..data.len().min(start.saturating_add(upto))];
            sent.chunks(PIECE).map(|c| Ok(Bytes::copy_from_slice(c))).collect::<Vec<Result<Bytes>>>()
        };
        let body = match fault {
            Some(Fault::Offline) => return Err(dropped()),
            Some(Fault::DropAfter(n)) => futures::stream::iter(pieces(n).into_iter().chain([Err(dropped())])).boxed(),
            Some(Fault::EndAfter(n)) => futures::stream::iter(pieces(n)).boxed(),
            Some(Fault::StallAfter(n)) => futures::stream::iter(pieces(n)).chain(futures::stream::pending()).boxed(),
            _ => futures::stream::iter(pieces(usize::MAX)).boxed(),
        };
        Ok(Download { body, start: start as u64, size: Some(data.len() as u64), etag: Some(etag) })
    }
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let d = std::env::temp_dir().join(format!("abc-resume-{}", new_account_id()));
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
    fn files(&self) -> Vec<String> {
        std::fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn data(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 7 % 251) as u8).collect()
}

fn recorder() -> (ReportFn, Arc<Mutex<Vec<Progress>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    (Arc::new(move |p| s.lock().unwrap().push(p)), seen)
}

async fn get(s: &Server, t: &Temp, point: &Checkpoint) -> std::result::Result<u64, TransferError> {
    resume_download(s, "c", "f", None, &t.0.join("f"), point, Arc::new(|_| {}), &CancelToken::new()).await
}

#[tokio::test(start_paused = true)]
async fn a_download_goes_on_where_it_was_interrupted() {
    let all = data(100);
    let s = Server::with(&all, &[Fault::DropAfter(40), Fault::Offline, Fault::EndAfter(20), Fault::StallAfter(10)]);
    let (t, point) = (Temp::new(), Checkpoint::default());
    let (report, seen) = recorder();
    let n = resume_download(&s, "c", "f", None, &t.0.join("f"), &point, report, &CancelToken::new()).await.unwrap();
    assert_eq!(n, 100);
    assert_eq!(std::fs::read(t.0.join("f")).unwrap(), all);
    assert_eq!(s.asked(), [0, 40, 40, 60, 70]);
    assert_eq!(t.files(), ["f"], "no partial file left");
    assert!(point.get().is_none());
    let seen = seen.lock().unwrap();
    assert_eq!(seen.iter().filter(|p| **p == Progress::Waiting).count(), 4);
    let mut done: Vec<u64> = seen.iter().filter_map(|p| if let Progress::Done(n) = p { Some(*n) } else { None }).collect();
    assert_eq!(done.last(), Some(&100));
    assert!(done.is_sorted(), "never counts a byte twice: {done:?}");
    done.dedup();
    assert_eq!(done.len(), 10);
}

#[tokio::test(start_paused = true)]
async fn a_download_can_go_on_after_a_restart() {
    let all = data(100);
    let s = Server::with(&all, &[Fault::DropAfter(30)]);
    s.faults.lock().unwrap().extend([Fault::Offline; 8]);
    let (t, point) = (Temp::new(), Checkpoint::default());
    let e = get(&s, &t, &point).await.unwrap_err();
    assert!(e.is_interrupted(), "gives up in the end: {e}");
    assert_eq!(t.files().len(), 1);
    assert!(t.files()[0].starts_with("f.") && t.files()[0].ends_with(".part"));

    let saved = serde_json::to_string(&point.get().unwrap()).unwrap();
    let point = Checkpoint::new(Some(serde_json::from_str(&saved).unwrap()));
    s.asked.lock().unwrap().clear();
    get(&s, &t, &point).await.unwrap();
    assert_eq!(s.asked(), [30]);
    assert_eq!(std::fs::read(t.0.join("f")).unwrap(), all);
    assert_eq!(t.files(), ["f"]);
}

#[tokio::test(start_paused = true)]
async fn a_changed_file_is_downloaded_from_the_start() {
    let s = Server::with(&data(100), &[Fault::DropAfter(30)]);
    s.faults.lock().unwrap().extend([Fault::Offline; 8]);
    let (t, point) = (Temp::new(), Checkpoint::default());
    get(&s, &t, &point).await.unwrap_err();
    let new: Vec<u8> = data(100).into_iter().rev().collect();
    s.change(&new);
    get(&s, &t, &point).await.unwrap();
    assert_eq!(std::fs::read(t.0.join("f")).unwrap(), new);
    assert_eq!(t.files(), ["f"], "the old partial file is gone");

    // A service that sends the whole file when asked for a part.
    let s = Server::with(&new, &[Fault::DropAfter(30), Fault::IgnoreRange]);
    let t = Temp::new();
    get(&s, &t, &Checkpoint::default()).await.unwrap();
    assert_eq!(std::fs::read(t.0.join("f")).unwrap(), new);
}

#[tokio::test(start_paused = true)]
async fn a_damaged_partial_file_is_not_used() {
    for shorter in [true, false] {
        let all = data(100);
        let s = Server::with(&all, &[Fault::DropAfter(50)]);
        s.faults.lock().unwrap().extend([Fault::Offline; 8]);
        let (t, point) = (Temp::new(), Checkpoint::default());
        get(&s, &t, &point).await.unwrap_err();
        let part = t.0.join(&t.files()[0]);
        if shorter {
            std::fs::write(&part, b"short").unwrap();
        } else {
            std::fs::remove_file(&part).unwrap();
        }
        get(&s, &t, &point).await.unwrap();
        assert_eq!(std::fs::read(t.0.join("f")).unwrap(), all);
    }
}

#[tokio::test(start_paused = true)]
async fn everything_already_here_is_still_checked() {
    let all = data(100);
    let s = Server::with(&all, &[]);
    let t = Temp::new();
    std::fs::write(t.0.join("f.abc123.part"), &all).unwrap();
    let whole = ResumePoint::Download { etag: "v1".into(), size: 100, saved: 100, tag: "abc123".into() };
    get(&s, &t, &Checkpoint::new(Some(whole))).await.unwrap();
    assert_eq!(s.asked(), [99]);
    assert_eq!(std::fs::read(t.0.join("f")).unwrap(), all);
}

#[tokio::test(start_paused = true)]
async fn cancelling_keeps_what_can_be_continued_until_it_is_discarded() {
    let s = Server::with(&data(100), &[Fault::StallAfter(30)]);
    let (t, point, cancel) = (Temp::new(), Checkpoint::default(), CancelToken::new());
    let c = cancel.clone();
    let report: ReportFn = Arc::new(move |p| {
        if p == Progress::Done(30) {
            c.cancel();
        }
    });
    let r = resume_download(&s, "c", "f", None, &t.0.join("f"), &point, report, &cancel).await;
    assert!(matches!(r, Err(TransferError::Cancelled)), "{r:?}");
    assert_eq!(t.files().len(), 1);
    point.discard_download(&t.0.join("f")).await;
    assert!(t.files().is_empty() && point.get().is_none());
}

#[tokio::test(start_paused = true)]
async fn failures_that_waiting_cannot_mend_are_reported_at_once() {
    let s = Server::with(b"", &[]);
    let t = Temp::new();
    get(&s, &t, &Checkpoint::default()).await.unwrap();
    assert_eq!(std::fs::read(t.0.join("f")).unwrap(), b"", "empty files work");

    let s = Server::with(&data(50), &[Fault::DropAfter(20)]);
    s.faults.lock().unwrap().extend([Fault::Offline; 8]);
    let e = download_blob(&s, "c", "f", &t.0.join("g"), Arc::new(|_| {}), &CancelToken::new()).await;
    assert!(e.is_err());
    assert_eq!(t.files(), ["f"], "the simple form leaves nothing behind");

    let missing = resume_upload(&s, "c", "f", &t.0.join("none"), &Checkpoint::default(), Arc::new(|_| {}), &CancelToken::new()).await;
    assert!(matches!(missing, Err(TransferError::Io { .. })));
}

async fn put(s: &Server, path: &Path, point: &Checkpoint) -> std::result::Result<u64, TransferError> {
    resume_upload(s, "c", "f", path, point, Arc::new(|_| {}), &CancelToken::new()).await
}

#[tokio::test(start_paused = true)]
async fn an_upload_goes_on_where_it_was_interrupted() {
    let s = Server::with(b"", &[Fault::DropAfter(40), Fault::DropAfter(70)]);
    let (t, point) = (Temp::new(), Checkpoint::default());
    let path = t.0.join("local");
    std::fs::write(&path, data(100)).unwrap();
    assert_eq!(put(&s, &path, &point).await.unwrap(), 100);
    assert_eq!(s.asked(), [0, 40, 70]);
    assert_eq!(s.content.lock().unwrap().0, data(100));
    assert!(point.get().is_none() && s.discarded.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_local_file_that_changed_is_uploaded_from_the_start() {
    let s = Server::with(b"", &[Fault::DropAfter(40); 9]);
    let (t, point) = (Temp::new(), Checkpoint::default());
    let path = t.0.join("local");
    std::fs::write(&path, data(100)).unwrap();
    put(&s, &path, &point).await.unwrap_err();
    assert!(matches!(point.get(), Some(ResumePoint::Upload { .. })));

    let new: Vec<u8> = data(100).into_iter().rev().collect();
    std::fs::write(&path, &new).unwrap(); // same size, later time
    s.faults.lock().unwrap().clear();
    s.asked.lock().unwrap().clear();
    put(&s, &path, &point).await.unwrap();
    assert_eq!(s.asked(), [0]);
    assert_eq!(s.content.lock().unwrap().0, new);
    assert_eq!(s.discarded.lock().unwrap().len(), 1);
    assert!(s.uploads.lock().unwrap().is_empty());
}
