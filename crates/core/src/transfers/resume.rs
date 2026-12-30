//! Transfers that survive interruptions.
//!
//! While a transfer runs, its [`Checkpoint`] says where another try can go on.
//! The caller may keep it (it can be saved) and pass it to a later call, or
//! discard it together with what it stands for:
//! - a download: the bytes in `<dest>.<tag>.part`, which is renamed over
//!   `dest` only when complete. It goes on only while the remote file has the
//!   same etag; otherwise it starts over.
//! - an upload: the backend's own session. It goes on only while the local
//!   file has the same size and modification time.

use std::{
    ffi::OsString,
    future::Future,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, UNIX_EPOCH},
};

use futures::TryStreamExt;
use serde::{Deserialize, Serialize};
use tokio::{
    fs::File,
    io::{AsyncSeekExt, AsyncWriteExt},
    time::Instant,
};

use crate::speed;
use crate::storage::{
    check, unless_cancelled, ByteStream, CancelToken, ContinueFrom, Download, ErrorKind, ProgressFn, SessionSlot, Storage, StorageError,
    TransferError, UploadSession, CANCEL_CHECK,
};

/// Pauses before trying again, in seconds. A transfer fails when it got no
/// further in this many tries in a row.
const WAITS: [u64; 8] = [1, 2, 5, 10, 20, 30, 30, 30];
/// A download that receives nothing for this long has lost its connection.
const STALLED: Duration = Duration::from_secs(60);
/// Downloaded bytes are forced to disk, and counted as safe, this often.
const SYNC_EVERY: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Bytes done of the whole file. Drops when a transfer has to start over.
    Done(u64),
    /// The connection was lost; trying again shortly.
    Waiting,
}

pub type ReportFn = Arc<dyn Fn(Progress) + Send + Sync>;

/// Where a transfer can go on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResumePoint {
    Download {
        etag: String,
        size: u64,
        /// Bytes known to be safely in the partial file.
        saved: u64,
        /// Part of the partial file's name, so that two downloads never share one.
        tag: String,
    },
    Upload {
        /// The local file as it was when the upload began.
        file: FileStamp,
        session: UploadSession,
    },
}

impl ResumePoint {
    /// Must be kept as a secret, not in a plain file.
    pub fn is_secret(&self) -> bool {
        matches!(self, ResumePoint::Upload { session, .. } if session.secret)
    }
}

/// Tells whether a local file was changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStamp {
    size: u64,
    modified_ns: u64,
}

impl FileStamp {
    /// `None` where the modification time isn't known.
    async fn of(path: &Path) -> Result<Option<Self>, TransferError> {
        let meta = tokio::fs::metadata(path).await.map_err(TransferError::io(path))?;
        let since = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        Ok(since.and_then(|d| u64::try_from(d.as_nanos()).ok()).map(|modified_ns| Self { size: meta.len(), modified_ns }))
    }
}

/// The current [`ResumePoint`] of a transfer, if it has one. Clones share it.
#[derive(Clone, Default)]
pub struct Checkpoint(Arc<Mutex<Option<ResumePoint>>>);

impl Checkpoint {
    pub fn new(point: Option<ResumePoint>) -> Self {
        Self(Arc::new(Mutex::new(point)))
    }

    pub fn get(&self) -> Option<ResumePoint> {
        self.0.lock().expect("checkpoint lock").clone()
    }

    fn set(&self, point: Option<ResumePoint>) {
        *self.0.lock().expect("checkpoint lock") = point;
    }

    /// Give up a download: delete its partial file.
    pub async fn discard_download(&self, dest: &Path) {
        if let Some(ResumePoint::Download { tag, .. }) = self.get() {
            let _ = tokio::fs::remove_file(part_path(dest, &tag)).await;
            self.set(None);
        }
    }

    /// Give up an upload: drop what the service has of it.
    pub async fn discard_upload(&self, s: &dyn Storage, container: &str, name: &str) {
        if let Some(ResumePoint::Upload { session, .. }) = self.get() {
            s.discard_upload(container, name, &session).await;
            self.set(None);
        }
    }
}

fn part_path(dest: &Path, tag: &str) -> PathBuf {
    let mut name: OsString = dest.as_os_str().to_owned();
    name.push(format!(".{tag}.part"));
    PathBuf::from(name)
}

/// Named like the partial file of a download, perhaps one that is paused.
pub(crate) fn is_partial(name: &str) -> bool {
    let tag = name.strip_suffix(".part").and_then(|n| n.rsplit_once('.')).map(|(_, tag)| tag);
    tag.is_some_and(|t| t.len() == 6 && t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

fn new_tag() -> String {
    let mut b = [0u8; 3];
    getrandom::fill(&mut b).expect("OS random number generator unavailable");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn interrupted(message: &str) -> TransferError {
    StorageError::new(ErrorKind::Interrupted, message).into()
}

// ---------- trying again ----------

/// Run `attempt` until it succeeds, fails for good, or gets no further.
async fn keep_trying<F>(report: &ReportFn, cancel: &CancelToken, mut attempt: impl FnMut(ProgressFn) -> F) -> Result<u64, TransferError>
where
    F: Future<Output = Result<u64, TransferError>>,
{
    let mut furthest = 0;
    let mut failures = 0;
    loop {
        let done = Arc::new(AtomicU64::new(0));
        let progress: ProgressFn = {
            let (done, report) = (done.clone(), report.clone());
            Arc::new(move |n| report(Progress::Done(done.fetch_add(n, Ordering::Relaxed) + n)))
        };
        let e = match attempt(progress).await {
            Err(e) if e.is_interrupted() => e,
            finished => return finished,
        };
        let reached = done.load(Ordering::Relaxed);
        if reached > furthest {
            furthest = reached;
            failures = 0;
        }
        let Some(wait) = WAITS.get(failures) else { return Err(e) };
        failures += 1;
        report(Progress::Waiting);
        let until = Instant::now() + Duration::from_secs(*wait);
        while Instant::now() < until {
            check(cancel)?;
            tokio::time::sleep(CANCEL_CHECK).await;
        }
        check(cancel)?;
    }
}

// ---------- uploads ----------

/// Upload the local file `path` to `container/name`, going on from `point` if
/// it can. Returns the file's size.
///
/// On failure or cancellation `point` may hold a place to go on from.
pub async fn resume_upload(
    s: &dyn Storage,
    container: &str,
    name: &str,
    path: &Path,
    point: &Checkpoint,
    report: ReportFn,
    cancel: &CancelToken,
) -> Result<u64, TransferError> {
    let size = keep_trying(&report, cancel, |progress| async move {
        let stamp = FileStamp::of(path).await?;
        let session = match point.get() {
            Some(ResumePoint::Upload { file, session }) if Some(&file) == stamp.as_ref() => Some(session),
            _ => None,
        };
        if session.is_none() {
            point.discard_upload(s, container, name).await; // of the file as it was before
        }
        let slot = {
            let point = point.clone();
            SessionSlot::new(session, move |session| {
                // Without a stamp a later try couldn't tell if the file changed,
                // but the session must be known to be discarded.
                let file = stamp.clone().unwrap_or(FileStamp { size: u64::MAX, modified_ns: 0 });
                point.set(session.map(|session| ResumePoint::Upload { file, session }));
            })
        };
        s.upload(container, name, path, &slot, progress, cancel).await
    })
    .await?;
    point.set(None);
    Ok(size)
}

// ---------- downloads ----------

/// Download `container/name` (or an earlier `version` of it) to `dest`, going
/// on from `point` if it can. Returns the file's size.
///
/// On failure or cancellation `point` may hold a place to go on from; if it
/// doesn't, no partial file is left either.
#[allow(clippy::too_many_arguments)]
pub async fn resume_download(
    s: &dyn Storage,
    container: &str,
    name: &str,
    version: Option<&str>,
    dest: &Path,
    point: &Checkpoint,
    report: ReportFn,
    cancel: &CancelToken,
) -> Result<u64, TransferError> {
    keep_trying(&report, cancel, |progress| async move {
        check(cancel)?;
        if let Some(dir) = dest.parent() {
            tokio::fs::create_dir_all(dir).await.map_err(TransferError::io(dir))?;
        }
        let (content, tag) = open(s, container, name, version, dest, point).await?;
        let part = part_path(dest, &tag);
        let result = receive(content, &part, dest, point, tag, progress, cancel).await;
        match (&result, point.get()) {
            (Ok(_), _) => point.set(None),
            (Err(_), Some(ResumePoint::Download { saved: 1.., .. })) => {}
            (Err(_), _) => {
                let _ = tokio::fs::remove_file(&part).await;
                point.set(None);
            }
        }
        result
    })
    .await
}

/// Ask for the content, from the checkpoint on if the file is still the same.
/// Also returns the tag of the partial file to write to.
async fn open(
    s: &dyn Storage,
    container: &str,
    name: &str,
    version: Option<&str>,
    dest: &Path,
    point: &Checkpoint,
) -> Result<(Download, String), StorageError> {
    if let Some(version) = version {
        let body = s.download_version(container, name, version).await?;
        return Ok((Download { body, start: 0, size: None, etag: None }, new_tag()));
    }
    if let Some(ResumePoint::Download { etag, size, saved, tag }) = point.get() {
        let have = tokio::fs::metadata(part_path(dest, &tag)).await.map_or(0, |m| m.len());
        if saved > 0 && saved <= size && have >= saved {
            // Asks for at least the last byte: that also checks that the file
            // is the same when all of it is already here.
            let from = ContinueFrom { offset: saved.min(size - 1), etag };
            match s.download_from(container, name, Some(&from)).await {
                Ok(d) if d.start == from.offset && d.etag.as_ref() == Some(&from.etag) && d.size == Some(size) => {
                    return Ok((d, tag));
                }
                Ok(_) => {}
                Err(e) if matches!(e.kind(), ErrorKind::Changed) => {}
                Err(e) => return Err(e),
            }
        }
        point.discard_download(dest).await;
    }
    Ok((s.download_from(container, name, None).await?, new_tag()))
}

async fn receive(
    content: Download,
    part: &Path,
    dest: &Path,
    point: &Checkpoint,
    tag: String,
    progress: ProgressFn,
    cancel: &CancelToken,
) -> Result<u64, TransferError> {
    let Download { mut body, start, size, etag } = content;
    let mark = |saved: u64| {
        if let (Some(etag), Some(size)) = (&etag, size) {
            point.set(Some(ResumePoint::Download { etag: etag.clone(), size, saved, tag: tag.clone() }));
        }
    };
    let mut file = File::options().create(true).write(true).truncate(false).open(part).await.map_err(TransferError::io(part))?;
    file.set_len(start).await.map_err(TransferError::io(part))?;
    file.seek(std::io::SeekFrom::Start(start)).await.map_err(TransferError::io(part))?;
    mark(start);
    if start > 0 {
        progress(start);
    }

    let mut at = start;
    let mut synced = start;
    let copied = async {
        while let Some(chunk) = next_chunk(&mut body, cancel).await? {
            check(cancel)?;
            file.write_all(&chunk).await.map_err(TransferError::io(part))?;
            at += chunk.len() as u64;
            progress(chunk.len() as u64);
            // Not reading for a while slows the sender down.
            if let Some(at) = speed::DOWNLOADS.spend(chunk.len()) {
                unless_cancelled(cancel, async {
                    tokio::time::sleep_until(at).await;
                    Ok::<_, TransferError>(())
                })
                .await?;
            }
            if at - synced >= SYNC_EVERY {
                sync(&mut file).await.map_err(TransferError::io(part))?;
                mark(at);
                synced = at;
            }
        }
        match size {
            Some(size) if size != at => Err(interrupted("the download ended early")),
            _ => Ok(()),
        }
    }
    .await;
    let safe = sync(&mut file).await;
    drop(file);
    if let Err(e) = copied {
        // More than the file has can't be a beginning of it.
        if safe.is_ok() && size.is_some_and(|size| at <= size) {
            mark(at);
        } else if safe.is_ok() {
            mark(0);
        }
        return Err(e);
    }
    safe.map_err(TransferError::io(part))?;
    tokio::fs::rename(part, dest).await.map_err(TransferError::io(dest))?;
    Ok(at)
}

async fn sync(file: &mut File) -> std::io::Result<()> {
    file.flush().await?;
    file.sync_all().await
}

/// The next bytes; notices cancellation and lost connections while waiting.
async fn next_chunk(body: &mut ByteStream, cancel: &CancelToken) -> Result<Option<bytes::Bytes>, TransferError> {
    let since = Instant::now();
    loop {
        match tokio::time::timeout(CANCEL_CHECK, body.try_next()).await {
            Ok(chunk) => return Ok(chunk?),
            Err(_) => check(cancel)?,
        }
        if since.elapsed() >= STALLED {
            return Err(interrupted("the download stalled"));
        }
    }
}
