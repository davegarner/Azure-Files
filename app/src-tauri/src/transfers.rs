//! The transfer queue: runs uploads, downloads and copies between accounts at most `MAX_CONCURRENT` at
//! a time, and pushes progress to the UI as `transfer-update` events.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use azure_blob_core::{
    accounts::AccountService,
    ops::PasteMode,
    storage::{CancelToken, ProgressFn, TransferError},
    transfers::{
        between::{copy_between, Side},
        download_blob, download_version,
        plan::TransferItem,
    },
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::files::{viewer::Show, watch::OpenedFiles, BlobRef};

const MAX_CONCURRENT: usize = 4;
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
pub const EVENT: &str = "transfer-update";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Upload,
    Download,
    /// From another account ([`TransferInfo::source`]); passes through a
    /// temporary file.
    Copy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

/// Where a copy between accounts comes from.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopySource {
    pub account_id: String,
    pub container: String,
    pub blob_name: String,
    /// A move: delete the original once its copy is good.
    pub remove: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferInfo {
    id: u64,
    kind: Kind,
    account_id: String,
    container: String,
    blob_name: String,
    /// Empty for copies.
    local_path: String,
    /// Set when an earlier version is downloaded.
    version: Option<String>,
    /// Set for copies.
    source: Option<CopySource>,
    total: u64,
    done: u64,
    status: Status,
    error: Option<String>,
}

/// What to do with a downloaded file when its job completes.
#[derive(Debug, Clone)]
pub struct FollowUp {
    pub show: Show,
    /// Blob last-modified as listed when the file was asked for.
    pub remote_ms: Option<i64>,
}

struct Job {
    info: TransferInfo,
    cancel: CancelToken,
    /// Bumped by Retry: a task still waiting for a slot from an earlier run
    /// sees a newer run and exits, so a job never runs twice at once.
    run: u64,
    follow_up: Option<FollowUp>,
}

type Jobs = HashMap<u64, Job>;

pub struct TransferManager {
    jobs: Mutex<Jobs>,
    next_id: AtomicU64,
    slots: Arc<Semaphore>,
}

impl Default for TransferManager {
    fn default() -> Self {
        Self { jobs: Mutex::new(HashMap::new()), next_id: AtomicU64::new(1), slots: Arc::new(Semaphore::new(MAX_CONCURRENT)) }
    }
}

impl TransferManager {
    // ---------- queueing ----------

    /// Queue one planned transfer; returns its id.
    pub fn enqueue(&self, app: &AppHandle, kind: Kind, account_id: &str, container: &str, item: &TransferItem) -> u64 {
        let info = {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            self.insert_job(&mut jobs, kind, account_id, container, item, None)
        };
        announce_and_spawn(app, info)
    }

    /// Queue a copy (or move) from another account; returns its id.
    pub fn enqueue_copy(
        &self,
        app: &AppHandle,
        source: CopySource,
        account_id: &str,
        container: &str,
        blob_name: String,
        size: u64,
    ) -> u64 {
        let item = TransferItem { blob_name, local_path: String::new(), size, exists: false };
        let info = {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            let id = self.insert_job(&mut jobs, Kind::Copy, account_id, container, &item, None).id;
            let info = &mut jobs.get_mut(&id).expect("just inserted").info;
            info.source = Some(source);
            info.clone()
        };
        announce_and_spawn(app, info)
    }

    /// Queue a download of an earlier version of a file; returns its id.
    pub fn enqueue_version(&self, app: &AppHandle, account_id: &str, container: &str, item: &TransferItem, version: String) -> u64 {
        let info = {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            let id = self.insert_job(&mut jobs, Kind::Download, account_id, container, item, None).id;
            let info = &mut jobs.get_mut(&id).expect("just inserted").info;
            info.version = Some(version);
            info.clone()
        };
        announce_and_spawn(app, info)
    }

    /// Queue an upload of a local file (used to save an opened file back).
    pub fn queue_upload(&self, app: &AppHandle, blob: &BlobRef, local_path: &str, size: u64) {
        let item = TransferItem { blob_name: blob.blob_name.clone(), local_path: local_path.to_string(), size, exists: true };
        self.enqueue(app, Kind::Upload, &blob.account_id, &blob.container, &item);
    }

    /// If a download into `local` is queued or running, have it do `follow_up`
    /// (when Some) once complete. False when there is none.
    pub fn join_download(&self, local: &str, follow_up: Option<&FollowUp>) -> bool {
        join_download(&mut self.jobs.lock().expect("jobs lock"), local, follow_up)
    }

    /// Join the download into `local`, or queue one. Checks and queues under
    /// one lock, so two quick Opens of the same blob share one download
    /// instead of both writing the same file.
    pub fn join_or_queue_download(&self, app: &AppHandle, blob: &BlobRef, local: &str, size: u64, follow_up: Option<FollowUp>) {
        let item = TransferItem { blob_name: blob.blob_name.clone(), local_path: local.to_string(), size, exists: false };
        let info = {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            if join_download(&mut jobs, local, follow_up.as_ref()) {
                return;
            }
            self.insert_job(&mut jobs, Kind::Download, &blob.account_id, &blob.container, &item, follow_up)
        };
        announce_and_spawn(app, info);
    }

    /// Add a queued job (caller holds the jobs lock and announces the returned info).
    fn insert_job(
        &self,
        jobs: &mut Jobs,
        kind: Kind,
        account_id: &str,
        container: &str,
        item: &TransferItem,
        follow_up: Option<FollowUp>,
    ) -> TransferInfo {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let info = TransferInfo {
            id,
            kind,
            account_id: account_id.to_string(),
            container: container.to_string(),
            blob_name: item.blob_name.clone(),
            local_path: item.local_path.clone(),
            version: None,
            source: None,
            total: item.size,
            done: 0,
            status: Status::Queued,
            error: None,
        };
        jobs.insert(id, Job { info: info.clone(), cancel: CancelToken::new(), run: 0, follow_up });
        info
    }

    // ---------- control ----------

    pub fn cancel(&self, app: &AppHandle, id: u64) {
        let queued = {
            let jobs = self.jobs.lock().expect("jobs lock");
            let Some(job) = jobs.get(&id) else { return };
            job.cancel.cancel();
            job.info.status == Status::Queued
        };
        if queued {
            self.update(app, id, |i| i.status = Status::Cancelled);
        }
    }

    pub fn retry(&self, app: AppHandle, id: u64) {
        {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            let Some(job) = jobs.get_mut(&id) else { return };
            if !matches!(job.info.status, Status::Failed | Status::Cancelled) {
                return;
            }
            job.cancel = CancelToken::new();
            job.run += 1;
        }
        self.update(&app, id, |i| {
            i.status = Status::Queued;
            i.done = 0;
            i.error = None;
        });
        spawn_job(app, id);
    }

    pub fn clear_finished(&self) {
        self.jobs.lock().expect("jobs lock").retain(|_, j| matches!(j.info.status, Status::Queued | Status::Running));
    }

    /// Every transfer, oldest first.
    pub fn list(&self) -> Vec<TransferInfo> {
        let mut v: Vec<_> = self.jobs.lock().expect("jobs lock").values().map(|j| j.info.clone()).collect();
        v.sort_by_key(|i| i.id);
        v
    }

    fn update(&self, app: &AppHandle, id: u64, f: impl FnOnce(&mut TransferInfo)) {
        let snapshot = {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            let Some(job) = jobs.get_mut(&id) else { return };
            f(&mut job.info);
            job.info.clone()
        };
        let _ = app.emit(EVENT, snapshot);
    }
}

fn join_download(jobs: &mut Jobs, local: &str, follow_up: Option<&FollowUp>) -> bool {
    let active = jobs.values_mut().find(|j| {
        j.info.kind == Kind::Download && j.info.version.is_none() && j.info.local_path == local && matches!(j.info.status, Status::Queued | Status::Running)
    });
    let Some(job) = active else { return false };
    if let Some(f) = follow_up {
        job.follow_up = Some(f.clone());
    }
    true
}

fn announce_and_spawn(app: &AppHandle, info: TransferInfo) -> u64 {
    let id = info.id;
    let _ = app.emit(EVENT, info);
    spawn_job(app.clone(), id);
    id
}

fn spawn_job(app: AppHandle, id: u64) {
    let run = {
        let mgr = app.state::<TransferManager>();
        let jobs = mgr.jobs.lock().expect("jobs lock");
        let Some(job) = jobs.get(&id) else { return };
        job.run
    };
    let slots = app.state::<TransferManager>().slots.clone();
    tauri::async_runtime::spawn(async move {
        let Ok(permit) = slots.acquire_owned().await else { return };
        // A running job's future is several KB. Boxing it only once a slot is
        // free keeps each of the (possibly 100,000s of) waiting tasks small.
        Box::pin(run_job(app, id, run, permit)).await;
    });
}

/// Where files on their way between accounts are kept meanwhile.
fn copies_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_cache_dir().map(|d| d.join("Copies")).map_err(|e| e.to_string())
}

/// Delete what a crash or quit during a copy left behind. Call before
/// anything is queued.
pub fn clear_unfinished_copies(app: &AppHandle) {
    if let Ok(dir) = copies_dir(app) {
        let _ = std::fs::remove_dir_all(dir); // usually there is none
    }
}

/// Why a job ended without completing.
enum Stopped {
    Cancelled,
    Failed(String),
}

/// Run job `id` (holding one of the `MAX_CONCURRENT` slots) unless it was
/// retried since this task was queued (`run` is then stale).
async fn run_job(app: AppHandle, id: u64, run: u64, _permit: OwnedSemaphorePermit) {
    let mgr = app.state::<TransferManager>();
    let accounts = app.state::<AccountService>();

    let (info, cancel) = {
        let jobs = mgr.jobs.lock().expect("jobs lock");
        let Some(job) = jobs.get(&id) else { return };
        if job.run != run {
            return; // retried while this task waited: the newer task runs it
        }
        (job.info.clone(), job.cancel.clone())
    };
    if cancel.is_cancelled() {
        mgr.update(&app, id, |i| i.status = Status::Cancelled);
        return;
    }
    mgr.update(&app, id, |i| {
        i.status = Status::Running;
        i.done = 0;
        i.error = None;
    });

    // Throttled progress events.
    let done = Arc::new(AtomicU64::new(0));
    let last_emit = Arc::new(Mutex::new(Instant::now()));
    let progress: ProgressFn = {
        let (app, done, last_emit) = (app.clone(), done.clone(), last_emit.clone());
        Arc::new(move |n| {
            let now_done = done.fetch_add(n, Ordering::Relaxed) + n;
            let mut last = last_emit.lock().expect("emit lock");
            if last.elapsed() >= PROGRESS_EVERY {
                *last = Instant::now();
                drop(last);
                app.state::<TransferManager>().update(&app, id, |i| i.done = now_done);
            }
        })
    };

    // Bytes moved, and anything the user should know although it worked.
    let result: Result<(u64, Option<String>), Stopped> = async {
        let client = accounts.client(&info.account_id).await.map_err(|e| Stopped::Failed(e.to_string()))?;
        let local = PathBuf::from(&info.local_path);
        let r = match info.kind {
            Kind::Upload => client.upload_file(&info.container, &info.blob_name, &local, progress, &cancel).await.map(|n| (n, None)),
            Kind::Download => match &info.version {
                Some(v) => download_version(&*client, &info.container, &info.blob_name, v, &local, progress, &cancel).await,
                None => download_blob(&*client, &info.container, &info.blob_name, &local, progress, &cancel).await,
            }
            .map(|n| (n, None)),
            Kind::Copy => {
                let source = info.source.as_ref().ok_or_else(|| Stopped::Failed("copy without a source".into()))?;
                let from = accounts.client(&source.account_id).await.map_err(|e| Stopped::Failed(e.to_string()))?;
                let src = Side { storage: &*from, container: &source.container };
                let dest = Side { storage: &*client, container: &info.container };
                let mode = if source.remove { PasteMode::Move } else { PasteMode::Copy };
                let temp = copies_dir(&app).map_err(Stopped::Failed)?;
                copy_between(src, &source.blob_name, dest, &info.blob_name, mode, &temp, progress, &cancel)
                    .await
                    .map(|c| (c.bytes, c.kept_original))
            }
        };
        r.map_err(|e| match e {
            TransferError::Cancelled => Stopped::Cancelled,
            e if e.is_auth() => Stopped::Failed(format!("Sign-in required: {e}")),
            e => Stopped::Failed(e.to_string()),
        })
    }
    .await;

    let final_done = done.load(Ordering::Relaxed);
    let open_error = if result.is_ok() { finish_file(&app, id, &info).await } else { None };
    mgr.update(&app, id, |i| match result {
        Ok((bytes, note)) => {
            i.status = Status::Completed;
            i.done = bytes;
            i.total = i.total.max(bytes);
            i.error = open_error.or(note);
        }
        Err(Stopped::Cancelled) => {
            i.status = Status::Cancelled;
            i.done = final_done;
        }
        Err(Stopped::Failed(e)) => {
            i.status = Status::Failed;
            i.done = final_done;
            i.error = Some(e);
        }
    });
}

/// After a successful transfer: show a downloaded file that was asked for, or
/// note that an opened file was saved back. Returns what went wrong, if anything.
async fn finish_file(app: &AppHandle, id: u64, info: &TransferInfo) -> Option<String> {
    let opened = app.state::<OpenedFiles>();
    match info.kind {
        Kind::Download => {
            // Read now: Open may have been requested while downloading.
            let follow_up = {
                let mgr = app.state::<TransferManager>();
                let jobs = mgr.jobs.lock().expect("jobs lock");
                jobs.get(&id).and_then(|j| j.follow_up.clone())
            }?;
            if matches!(follow_up.show, Show::Open(_)) {
                let blob = BlobRef {
                    account_id: info.account_id.clone(),
                    container: info.container.clone(),
                    blob_name: info.blob_name.clone(),
                };
                opened.track(&info.local_path, &blob, follow_up.remote_ms, true);
            }
            follow_up.show.run(&info.local_path).err().map(|e| format!("Downloaded, but couldn't open it: {e}"))
        }
        Kind::Upload => {
            if opened.is_tracked(&info.local_path) {
                // Saved back from an opened file: the copy now matches the blob.
                let remote_ms = async {
                    let client = app.state::<AccountService>().client(&info.account_id).await.ok()?;
                    client.properties(&info.container, &info.blob_name).await.ok()?.last_modified_ms
                }
                .await;
                opened.mark_uploaded(&info.local_path, remote_ms);
            }
            None
        }
        Kind::Copy => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_open_joins_the_active_download_only() {
        let mgr = TransferManager::default();
        let item = TransferItem { blob_name: "a".into(), local_path: "/c/a".into(), size: 1, exists: false };
        let id = mgr.insert_job(&mut mgr.jobs.lock().unwrap(), Kind::Download, "acct", "c", &item, None).id;
        let shown = |mgr: &TransferManager| mgr.jobs.lock().unwrap()[&id].follow_up.as_ref().map(|f| f.remote_ms);

        assert!(!mgr.join_download("/c/other", None));
        let open = FollowUp { show: Show::Open(None), remote_ms: Some(5) };
        assert!(mgr.join_download("/c/a", Some(&open)));
        assert_eq!(shown(&mgr), Some(Some(5)));
        assert!(mgr.join_download("/c/a", None), "a drag joins without changing what happens next");
        assert_eq!(shown(&mgr), Some(Some(5)));

        mgr.jobs.lock().unwrap().get_mut(&id).unwrap().info.status = Status::Completed;
        assert!(!mgr.join_download("/c/a", Some(&open)), "a finished download is not joined");
        mgr.clear_finished();
        assert!(mgr.list().is_empty());
    }
}
