//! The transfer queue: runs uploads, downloads and copies between accounts at most `MAX_CONCURRENT` at
//! a time, and pushes progress to the UI as `transfer-update` events. Jobs that
//! are not finished are saved (see [`saved`]) and come back paused.

mod notify;
#[cfg(target_os = "macos")]
mod notify_mac;
mod saved;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use azure_blob_core::{
    accounts::{new_account_id, AccountService},
    ops::PasteMode,
    storage::{CancelToken, TransferError},
    transfers::{
        between::{copy_between, Side},
        plan::TransferItem,
        resume_download, resume_upload, Checkpoint, Progress, ReportFn, ResumePoint,
    },
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use notify::Batch;
use saved::SavedJob;

use crate::{
    files::{settings::SettingsState, viewer::Show, watch::OpenedFiles, BlobRef},
    MAIN_WINDOW,
};

const MAX_CONCURRENT: usize = 4;
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// Unfinished jobs are saved this often while something changes, less often
/// when there are very many.
const SAVE_EVERY: Duration = Duration::from_secs(2);
/// Closing the app waits at most this long for downloads to stop.
const CLOSE_WITHIN: Duration = Duration::from_secs(2);
const JOBS_PER_EXTRA_SECOND: usize = 1000;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Running,
    /// Stopped by the user or by closing the app, to go on later.
    Paused,
    Completed,
    Failed,
    Cancelled,
}

/// Where a copy between accounts comes from.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopySource {
    pub account_id: String,
    pub container: String,
    pub blob_name: String,
    /// A move: delete the original once its copy is good.
    pub remove: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// Running, but the connection was lost: trying again shortly.
    waiting: bool,
    /// Another run goes on where this one stopped instead of starting over.
    resumable: bool,
}

impl TransferInfo {
    /// Going on is possible at all: copies pass through a temporary file that
    /// is not kept, and old versions can't be asked for in part.
    fn can_pause(&self) -> bool {
        self.kind != Kind::Copy && self.version.is_none()
    }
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
    /// Names the job across restarts.
    key: String,
    /// Where to go on after an interruption.
    point: Checkpoint,
    /// What the credential store holds of `point`.
    secret: Secret,
    /// Stopping is a pause, not a cancellation.
    pausing: bool,
    /// Come back after a restart. Not for copies made to open a file: the
    /// user would open it again.
    keep: bool,
}

/// A resume point in the credential store.
#[derive(Clone, PartialEq)]
enum Secret {
    None,
    /// From an earlier run of the app; read when the job runs again.
    Unread,
    Stored(ResumePoint),
}

type Jobs = HashMap<u64, Job>;

pub struct TransferManager {
    jobs: Mutex<Jobs>,
    next_id: AtomicU64,
    slots: Arc<Semaphore>,
    /// Where unfinished jobs are saved.
    file: Option<PathBuf>,
    changed: AtomicBool,
    saving: Mutex<()>,
    batch: Mutex<Batch>,
}

impl Default for TransferManager {
    fn default() -> Self {
        Self {
            jobs: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            slots: Arc::new(Semaphore::new(MAX_CONCURRENT)),
            file: None,
            changed: AtomicBool::new(false),
            saving: Mutex::new(()),
            batch: Mutex::default(),
        }
    }
}

impl TransferManager {
    // ---------- across restarts ----------

    /// A queue with the unfinished jobs saved in `file`. They wait for the
    /// user: the files may have changed since they were queued.
    pub fn load(file: PathBuf) -> Self {
        let mgr = Self { file: Some(file.clone()), ..Self::default() };
        {
            let mut jobs = mgr.jobs.lock().expect("jobs lock");
            for job in saved::load(&file) {
                let id = mgr.next_id.fetch_add(1, Ordering::SeqCst);
                let mut info = job.info;
                info.id = id;
                info.waiting = false;
                if info.status != Status::Failed {
                    info.status = Status::Paused;
                }
                let safe = match &job.point {
                    Some(ResumePoint::Download { saved, .. }) => *saved,
                    Some(ResumePoint::Upload { .. }) => info.done,
                    None if job.point_is_secret => info.done,
                    None => 0,
                };
                info.resumable = safe > 0;
                info.done = safe;
                let secret = if job.point_is_secret { Secret::Unread } else { Secret::None };
                jobs.insert(id, Job { key: job.key, point: Checkpoint::new(job.point), secret, ..Job::new(info, None) });
            }
        }
        mgr
    }

    /// Save the unfinished jobs, if anything changed since the last time.
    pub fn save(&self) {
        let Some(file) = &self.file else { return };
        let _one_at_a_time = self.saving.lock().expect("saving lock");
        if !self.changed.swap(false, Ordering::SeqCst) {
            return;
        }
        let mut list: Vec<(SavedJob, Secret)> = {
            let jobs = self.jobs.lock().expect("jobs lock");
            let kept = jobs.values().filter(|j| j.keep && !matches!(j.info.status, Status::Completed | Status::Cancelled));
            kept.map(|j| (SavedJob { key: j.key.clone(), info: j.info.clone(), point: j.point.get(), point_is_secret: false }, j.secret.clone()))
                .collect()
        };
        list.sort_by_key(|(j, _)| j.info.id);
        let transfers = list
            .into_iter()
            .map(|(mut job, secret)| {
                match job.point.take_if(|p| p.is_secret()) {
                    Some(p) => job.point_is_secret = secret == Secret::Stored(p.clone()) || self.store_secret(&job, p),
                    None => job.point_is_secret = secret == Secret::Unread,
                }
                job
            })
            .collect();
        if saved::store(file, transfers).is_err() {
            self.changed.store(true, Ordering::SeqCst); // try again later
        }
    }

    /// Before the app closes: let running downloads put what they have on
    /// disk (this takes a moment; uploads are safe at the service), and save.
    pub fn close(&self, app: &AppHandle) {
        let running = |mgr: &Self| -> Vec<u64> {
            let jobs = mgr.jobs.lock().expect("jobs lock");
            let of = jobs.values().filter(|j| j.info.kind == Kind::Download && j.info.status == Status::Running && j.info.can_pause());
            of.map(|j| j.info.id).collect()
        };
        for id in running(self) {
            self.pause(app, id);
        }
        let until = Instant::now() + CLOSE_WITHIN;
        while !running(self).is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.changed.store(true, Ordering::SeqCst);
        self.save();
    }

    /// Put a resume point in the credential store (slow: not under the lock).
    fn store_secret(&self, job: &SavedJob, point: ResumePoint) -> bool {
        if !saved::store_secret(&job.key, &point) {
            return false;
        }
        let mut jobs = self.jobs.lock().expect("jobs lock");
        match jobs.get_mut(&job.info.id) {
            Some(j) if !matches!(j.info.status, Status::Completed | Status::Cancelled) => {
                j.secret = Secret::Stored(point);
                true
            }
            // Ended meanwhile: nobody else will delete it.
            _ => {
                drop(jobs);
                saved::delete_secret(&job.key);
                false
            }
        }
    }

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
            let info = self.insert_job(&mut jobs, Kind::Download, &blob.account_id, &blob.container, &item, follow_up);
            jobs.get_mut(&info.id).expect("just inserted").keep = false;
            info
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
            waiting: false,
            resumable: false,
        };
        jobs.insert(id, Job::new(info.clone(), follow_up));
        self.changed.store(true, Ordering::SeqCst);
        info
    }

    // ---------- control ----------

    /// Stop a job for good and drop what it has done so far.
    pub fn cancel(&self, app: &AppHandle, id: u64) {
        let ended = {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            let Some(job) = jobs.get_mut(&id) else { return };
            if matches!(job.info.status, Status::Completed | Status::Cancelled) {
                return;
            }
            job.pausing = false;
            job.cancel.cancel();
            // A running job ends itself.
            (job.info.status != Status::Running).then(|| {
                job.info.status = Status::Cancelled;
                job.take_leftovers()
            })
        };
        if let Some(left) = ended {
            self.update(app, id, |i| {
                i.done = 0;
                i.error = None;
                i.resumable = false;
            });
            tauri::async_runtime::spawn(left.discard(app.clone()));
            self.notify_if_over(app);
        }
    }

    /// Stop a job, keeping what it has done so far.
    pub fn pause(&self, app: &AppHandle, id: u64) {
        let queued = {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            let Some(job) = jobs.get_mut(&id) else { return };
            if !matches!(job.info.status, Status::Queued | Status::Running) || !job.info.can_pause() || job.cancel.is_cancelled() {
                return;
            }
            job.pausing = true;
            job.cancel.cancel();
            job.info.status == Status::Queued
        };
        if queued {
            self.update(app, id, |i| i.status = Status::Paused);
            self.notify_if_over(app);
        }
    }

    /// Run a stopped job again, from where it was if that is possible.
    pub fn retry(&self, app: AppHandle, id: u64) {
        {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            let Some(job) = jobs.get_mut(&id) else { return };
            if !matches!(job.info.status, Status::Failed | Status::Cancelled | Status::Paused) {
                return;
            }
            job.cancel = CancelToken::new();
            job.pausing = false;
            job.run += 1;
            // Set here, so that two quick clicks don't run it twice.
            job.info.status = Status::Queued;
        }
        self.update(&app, id, |i| {
            i.error = None;
            if !i.resumable {
                i.done = 0;
            }
        });
        spawn_job(app, id);
    }

    /// Run every paused job again.
    pub fn resume_all(&self, app: &AppHandle) {
        let mut paused: Vec<u64> = {
            let jobs = self.jobs.lock().expect("jobs lock");
            jobs.values().filter(|j| j.info.status == Status::Paused).map(|j| j.info.id).collect()
        };
        paused.sort_unstable();
        for id in paused {
            self.retry(app.clone(), id);
        }
    }

    /// Forget completed, failed and cancelled jobs.
    pub fn clear_finished(&self, app: &AppHandle) {
        for left in self.take_finished() {
            tauri::async_runtime::spawn(left.discard(app.clone()));
        }
    }

    /// Remove finished jobs; returns what failed ones left behind.
    fn take_finished(&self) -> Vec<Leftovers> {
        let mut left = Vec::new();
        self.jobs.lock().expect("jobs lock").retain(|_, j| {
            let finished = matches!(j.info.status, Status::Completed | Status::Failed | Status::Cancelled);
            if finished && j.info.status == Status::Failed {
                left.push(j.take_leftovers());
            }
            !finished
        });
        self.changed.store(true, Ordering::SeqCst);
        left.retain(|l| l.secret != Secret::None || l.point.get().is_some());
        left
    }

    /// Every transfer, oldest first.
    pub fn list(&self) -> Vec<TransferInfo> {
        let mut v: Vec<_> = self.jobs.lock().expect("jobs lock").values().map(|j| j.info.clone()).collect();
        v.sort_by_key(|i| i.id);
        v
    }

    /// When nothing is left to do, say so if the user is looking elsewhere.
    fn notify_if_over(&self, app: &AppHandle) {
        let busy = self.jobs.lock().expect("jobs lock").values().any(|j| matches!(j.info.status, Status::Queued | Status::Running));
        if busy {
            return;
        }
        let Some(text) = self.batch.lock().expect("batch lock").close() else { return };
        let watching = app.get_webview_window(MAIN_WINDOW).is_some_and(|w| w.is_focused().unwrap_or(false));
        if !watching && app.state::<SettingsState>().notifies_when_done() {
            notify::show(app, "Azure Blob Client", &text);
        }
    }

    fn update(&self, app: &AppHandle, id: u64, f: impl FnOnce(&mut TransferInfo)) {
        let snapshot = {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            let Some(job) = jobs.get_mut(&id) else { return };
            f(&mut job.info);
            job.info.clone()
        };
        self.changed.store(true, Ordering::SeqCst);
        let _ = app.emit(EVENT, snapshot);
    }
}

impl Job {
    fn new(info: TransferInfo, follow_up: Option<FollowUp>) -> Self {
        Self {
            info,
            cancel: CancelToken::new(),
            run: 0,
            follow_up,
            key: format!("transfer-{}", new_account_id()),
            point: Checkpoint::default(),
            secret: Secret::None,
            pausing: false,
            keep: true,
        }
    }

    /// Take away what the job could go on from, so a new run starts over.
    fn take_leftovers(&mut self) -> Leftovers {
        Leftovers {
            key: std::mem::replace(&mut self.key, format!("transfer-{}", new_account_id())),
            info: self.info.clone(),
            point: std::mem::take(&mut self.point),
            secret: std::mem::replace(&mut self.secret, Secret::None),
        }
    }
}

/// What an abandoned job left on this computer and at the service.
struct Leftovers {
    key: String,
    info: TransferInfo,
    point: Checkpoint,
    secret: Secret,
}

impl Leftovers {
    async fn discard(self, app: AppHandle) {
        let Self { key, info, mut point, secret } = self;
        if secret != Secret::None {
            let k = key.clone();
            let read = secret == Secret::Unread;
            let stored = tauri::async_runtime::spawn_blocking(move || {
                let p = if read { saved::load_secret(&k) } else { None };
                saved::delete_secret(&k);
                p
            });
            if let (true, Ok(p)) = (read, stored.await) {
                point = Checkpoint::new(p);
            }
        }
        match point.get() {
            Some(ResumePoint::Download { .. }) => point.discard_download(Path::new(&info.local_path)).await,
            Some(ResumePoint::Upload { .. }) => {
                if let Ok(client) = app.state::<AccountService>().client(&info.account_id).await {
                    point.discard_upload(&*client, &info.container, &info.blob_name).await;
                }
            }
            None => {}
        }
    }
}

/// Save changes to the queue in the background.
pub fn start_saving(app: AppHandle) {
    std::thread::spawn(move || {
        loop {
            let mgr = app.state::<TransferManager>();
            let many = mgr.jobs.lock().expect("jobs lock").len() / JOBS_PER_EXTRA_SECOND;
            std::thread::sleep(SAVE_EVERY + Duration::from_secs(many as u64));
            mgr.save();
        }
    });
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

    let (info, cancel, key, unread) = {
        let jobs = mgr.jobs.lock().expect("jobs lock");
        let Some(job) = jobs.get(&id) else { return };
        // Retried while this task waited (the newer task runs it), or stopped.
        if job.run != run || job.info.status != Status::Queued {
            return;
        }
        (job.info.clone(), job.cancel.clone(), job.key.clone(), job.secret == Secret::Unread)
    };
    let stored = if unread {
        tauri::async_runtime::spawn_blocking(move || saved::load_secret(&key)).await.ok().flatten()
    } else {
        None
    };
    let point = {
        let mut jobs = mgr.jobs.lock().expect("jobs lock");
        let Some(job) = jobs.get_mut(&id) else { return };
        if job.run != run || job.info.status != Status::Queued {
            return;
        }
        if let Some(p) = stored {
            job.point = Checkpoint::new(Some(p.clone()));
            job.secret = Secret::Stored(p);
        }
        job.info.status = Status::Running;
        job.point.clone()
    };
    mgr.batch.lock().expect("batch lock").started();
    mgr.update(&app, id, |i| {
        i.error = None;
        if !i.resumable {
            i.done = 0;
        }
    });

    // Throttled progress events.
    let done = Arc::new(AtomicU64::new(if info.resumable { info.done } else { 0 }));
    let waiting = Arc::new(AtomicBool::new(false));
    let last_emit = Arc::new(Mutex::new(Instant::now()));
    let report: ReportFn = {
        let (app, done) = (app.clone(), done.clone());
        Arc::new(move |p| match p {
            Progress::Waiting => {
                waiting.store(true, Ordering::Relaxed);
                app.state::<TransferManager>().update(&app, id, |i| i.waiting = true);
            }
            Progress::Done(n) => {
                done.store(n, Ordering::Relaxed);
                let mut last = last_emit.lock().expect("emit lock");
                if waiting.swap(false, Ordering::Relaxed) || last.elapsed() >= PROGRESS_EVERY {
                    *last = Instant::now();
                    drop(last);
                    app.state::<TransferManager>().update(&app, id, |i| {
                        i.done = n;
                        i.waiting = false;
                    });
                }
            }
        })
    };

    // Bytes moved, and anything the user should know although it worked.
    let result: Result<(u64, Option<String>), Stopped> = async {
        let client = accounts.client(&info.account_id).await.map_err(|e| Stopped::Failed(e.to_string()))?;
        let local = PathBuf::from(&info.local_path);
        let r = match info.kind {
            Kind::Upload => {
                resume_upload(&*client, &info.container, &info.blob_name, &local, &point, report, &cancel).await.map(|n| (n, None))
            }
            Kind::Download => {
                let version = info.version.as_deref();
                resume_download(&*client, &info.container, &info.blob_name, version, &local, &point, report, &cancel)
                    .await
                    .map(|n| (n, None))
            }
            Kind::Copy => {
                let source = info.source.as_ref().ok_or_else(|| Stopped::Failed("copy without a source".into()))?;
                let from = accounts.client(&source.account_id).await.map_err(|e| Stopped::Failed(e.to_string()))?;
                let src = Side { storage: &*from, container: &source.container };
                let dest = Side { storage: &*client, container: &info.container };
                let mode = if source.remove { PasteMode::Move } else { PasteMode::Copy };
                let temp = copies_dir(&app).map_err(Stopped::Failed)?;
                copy_between(src, &source.blob_name, dest, &info.blob_name, mode, &temp, report, &cancel)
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
    let can_go_on = point.get().is_some();
    let left = {
        let mut jobs = mgr.jobs.lock().expect("jobs lock");
        let Some(job) = jobs.get_mut(&id) else { return };
        let i = &mut job.info;
        i.waiting = false;
        i.resumable = false;
        i.done = final_done;
        let abandoned = match result {
            Ok((bytes, note)) => {
                i.status = Status::Completed;
                i.done = bytes;
                i.total = i.total.max(bytes);
                i.error = open_error.or(note);
                true
            }
            Err(Stopped::Cancelled) if job.pausing => {
                i.status = Status::Paused;
                i.resumable = can_go_on;
                false
            }
            Err(Stopped::Cancelled) => {
                i.status = Status::Cancelled;
                true
            }
            Err(Stopped::Failed(e)) => {
                i.status = Status::Failed;
                i.resumable = can_go_on;
                i.error = Some(e);
                false
            }
        };
        mgr.batch.lock().expect("batch lock").ended(job.info.status, &job.info.blob_name);
        abandoned.then(|| job.take_leftovers())
    };
    mgr.update(&app, id, |_| {}); // tell the UI
    mgr.notify_if_over(&app);
    if let Some(left) = left {
        left.discard(app.clone()).await;
    }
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
        mgr.take_finished();
        assert!(mgr.list().is_empty());
    }

    #[test]
    fn unfinished_jobs_come_back_paused() {
        let dir = std::env::temp_dir().join(new_account_id());
        let file = dir.join("transfers.json");
        let mgr = TransferManager::load(file.clone());
        assert!(mgr.list().is_empty());
        let add = |name: &str, status, point: Option<ResumePoint>| {
            let item = TransferItem { blob_name: name.into(), local_path: format!("/c/{name}"), size: 9, exists: false };
            let mut jobs = mgr.jobs.lock().unwrap();
            let id = mgr.insert_job(&mut jobs, Kind::Download, "acct", "c", &item, None).id;
            let job = jobs.get_mut(&id).unwrap();
            job.info.status = status;
            job.info.done = 5;
            job.point = Checkpoint::new(point);
            id
        };
        let point = ResumePoint::Download { etag: "e".into(), size: 9, saved: 5, tag: "abc123".into() };
        add("done", Status::Completed, None);
        add("running", Status::Running, Some(point.clone()));
        add("queued", Status::Queued, None);
        add("failed", Status::Failed, Some(point.clone()));
        add("cancelled", Status::Cancelled, None);
        let opened = add("opened", Status::Running, None);
        mgr.jobs.lock().unwrap().get_mut(&opened).unwrap().keep = false;
        mgr.save();

        let back = TransferManager::load(file.clone());
        let seen: Vec<_> = back.list().into_iter().map(|i| (i.blob_name, i.status, i.done, i.resumable)).collect();
        assert_eq!(
            seen,
            [
                ("running".to_string(), Status::Paused, 5, true),
                ("queued".to_string(), Status::Paused, 0, false),
                ("failed".to_string(), Status::Failed, 5, true),
            ]
        );
        assert_eq!(back.jobs.lock().unwrap()[&1].point.get(), Some(point));

        // Paused jobs are not finished; a failed one leaves something to clean up.
        assert_eq!(back.take_finished().len(), 1);
        assert_eq!(back.list().len(), 2);
        back.jobs.lock().unwrap().clear();
        back.save();
        assert!(!file.exists(), "nothing left to remember");

        std::fs::write(&file, "not json").unwrap();
        assert!(TransferManager::load(file).list().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_upload_address_is_kept_in_the_credential_store_only() {
        use azure_blob_core::storage::UploadSession;
        keyring_core::set_default_store(keyring_core::mock::Store::new().unwrap());
        let dir = std::env::temp_dir().join(new_account_id());
        let file = dir.join("transfers.json");
        let mgr = TransferManager::load(file.clone());
        let point: ResumePoint = serde_json::from_value(serde_json::json!({ "upload": {
            "file": { "size": 9, "modified_ns": 1 },
            "session": UploadSession { id: "https://upload/top-secret".into(), secret: true },
        }}))
        .unwrap();
        let item = TransferItem { blob_name: "a".into(), local_path: "/a".into(), size: 9, exists: false };
        let key = {
            let mut jobs = mgr.jobs.lock().unwrap();
            let id = mgr.insert_job(&mut jobs, Kind::Upload, "acct", "c", &item, None).id;
            let job = jobs.get_mut(&id).unwrap();
            job.info.status = Status::Paused;
            job.info.done = 5;
            job.point = Checkpoint::new(Some(point.clone()));
            job.key.clone()
        };
        mgr.save();
        assert!(!std::fs::read_to_string(&file).unwrap().contains("top-secret"));
        assert_eq!(saved::load_secret(&key), Some(point.clone()));

        // Saving again before it ran keeps the reference to it.
        let back = TransferManager::load(file.clone());
        back.changed.store(true, Ordering::SeqCst);
        back.save();
        let back = TransferManager::load(file);
        assert!(back.list()[0].resumable && back.jobs.lock().unwrap()[&1].secret == Secret::Unread);
        assert_eq!(back.jobs.lock().unwrap()[&1].key, key);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
