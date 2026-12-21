//! Transfer queue: plans uploads/downloads (with conflict detection), runs
//! them at most `MAX_CONCURRENT` at a time, and pushes progress to the UI as
//! `transfer-update` events.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use azure_blob_core::transfers::{
    self as core_tx, download_blob, expand_uploads, list_all_under, local_path_for, upload_file,
    CancelToken, TransferError,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::{
    settings::SettingsState,
    state::{AppState, CommandError},
    watch::OpenedFiles,
};

const MAX_CONCURRENT: usize = 4;
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
pub const EVENT: &str = "transfer-update";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Upload,
    Download,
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

/// One file to transfer, as planned and confirmed by the UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub blob_name: String,
    pub local_path: String,
    pub size: u64,
    /// Destination already exists (blob for uploads, file for downloads).
    #[serde(default)]
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferInfo {
    id: u64,
    kind: Kind,
    account_id: String,
    container: String,
    blob_name: String,
    local_path: String,
    total: u64,
    done: u64,
    status: Status,
    error: Option<String>,
}

/// What to do with a downloaded file when its job completes.
#[derive(Debug, Clone)]
enum After {
    /// Open it (and watch it for saves); app to use, None = system default.
    Open(Option<String>),
    /// macOS Quick Look preview (read-only, not watched).
    QuickLook,
}

struct Job {
    info: TransferInfo,
    cancel: CancelToken,
    /// Bumped by Retry: a task still waiting for a slot from an earlier run
    /// sees a newer run and exits, so a job never runs twice at once.
    run: u64,
    after: Option<After>,
    /// Blob last-modified as listed when Open was requested.
    remote_ms: Option<i64>,
}

pub struct TransferManager {
    jobs: Mutex<HashMap<u64, Job>>,
    next_id: AtomicU64,
    slots: Arc<Semaphore>,
}

impl Default for TransferManager {
    fn default() -> Self {
        Self { jobs: Mutex::new(HashMap::new()), next_id: AtomicU64::new(1), slots: Arc::new(Semaphore::new(MAX_CONCURRENT)) }
    }
}

impl TransferManager {
    fn update(&self, app: &AppHandle, id: u64, f: impl FnOnce(&mut TransferInfo)) {
        let snapshot = {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            let Some(job) = jobs.get_mut(&id) else { return };
            f(&mut job.info);
            job.info.clone()
        };
        let _ = app.emit(EVENT, snapshot);
    }

    fn enqueue(&self, app: &AppHandle, kind: Kind, account_id: &str, container: &str, item: &Item) -> u64 {
        let info = {
            let mut jobs = self.jobs.lock().expect("jobs lock");
            self.insert_job(&mut jobs, kind, account_id, container, item, None, None)
        };
        let id = info.id;
        let _ = app.emit(EVENT, info);
        id
    }

    /// Add a queued job (caller holds the jobs lock and emits the returned info).
    #[allow(clippy::too_many_arguments)]
    fn insert_job(
        &self,
        jobs: &mut HashMap<u64, Job>,
        kind: Kind,
        account_id: &str,
        container: &str,
        item: &Item,
        after: Option<After>,
        remote_ms: Option<i64>,
    ) -> TransferInfo {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let info = TransferInfo {
            id,
            kind,
            account_id: account_id.to_string(),
            container: container.to_string(),
            blob_name: item.blob_name.clone(),
            local_path: item.local_path.clone(),
            total: item.size,
            done: 0,
            status: Status::Queued,
            error: None,
        };
        jobs.insert(id, Job { info: info.clone(), cancel: CancelToken::new(), run: 0, after, remote_ms });
        info
    }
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

/// Run job `id` (holding one of the `MAX_CONCURRENT` slots) unless it was
/// retried since this task was queued (`run` is then stale).
async fn run_job(app: AppHandle, id: u64, run: u64, _permit: OwnedSemaphorePermit) {
    let mgr = app.state::<TransferManager>();
    let state = app.state::<AppState>();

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
    let progress: core_tx::ProgressFn = {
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

    let result: Result<u64, String> = async {
        let client = state.client(&info.account_id).await.map_err(|e| e.message().to_string())?;
        let local = PathBuf::from(&info.local_path);
        let r = match info.kind {
            Kind::Upload => upload_file(&client, &info.container, &info.blob_name, &local, progress, &cancel).await,
            Kind::Download => download_blob(&client, &info.container, &info.blob_name, &local, progress, &cancel).await,
        };
        r.map_err(|e| match e {
            TransferError::Cancelled => "__cancelled__".to_string(),
            e if e.is_auth() => format!("Sign-in required: {e}"),
            e => e.to_string(),
        })
    }
    .await;

    let final_done = done.load(Ordering::Relaxed);
    let opened = app.state::<OpenedFiles>();
    let open_error = match (&result, info.kind) {
        (Ok(_), Kind::Download) => {
            // Read now: Open may have been requested while downloading.
            let (after, remote_ms) = {
                let jobs = mgr.jobs.lock().expect("jobs lock");
                jobs.get(&id).map(|j| (j.after.clone(), j.remote_ms)).unwrap_or((None, None))
            };
            if matches!(after, Some(After::Open(_))) {
                opened.track(&info.local_path, &info.account_id, &info.container, &info.blob_name, remote_ms, true);
            }
            after.and_then(|a| run_after(&a, &info.local_path).err()).map(|e| format!("Downloaded, but couldn't open it: {e}"))
        }
        (Ok(_), Kind::Upload) if opened.is_tracked(&info.local_path) => {
            // Saved back from an opened file: the copy now matches the blob.
            let remote_ms = async {
                let client = state.client(&info.account_id).await.ok()?;
                azure_blob_core::ops::blob_properties(&client, &info.container, &info.blob_name).await.ok()?.last_modified_ms
            }
            .await;
            opened.mark_uploaded(&info.local_path, remote_ms);
            None
        }
        _ => None,
    };
    mgr.update(&app, id, |i| match result {
        Ok(bytes) => {
            i.status = Status::Completed;
            i.done = bytes;
            i.total = i.total.max(bytes);
            i.error = open_error;
        }
        Err(e) if e == "__cancelled__" => {
            i.status = Status::Cancelled;
            i.done = final_done;
        }
        Err(e) => {
            i.status = Status::Failed;
            i.done = final_done;
            i.error = Some(e);
        }
    });
}

// ---------- planning ----------

#[tauri::command]
pub async fn plan_upload(
    state: State<'_, AppState>,
    account_id: String,
    container: String,
    prefix: String,
    paths: Vec<String>,
) -> Result<Vec<Item>, CommandError> {
    let client = state.client(&account_id).await?;
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let expanded = tauri::async_runtime::spawn_blocking(move || expand_uploads(&paths, &prefix))
        .await
        .map_err(CommandError::internal)?
        .map_err(CommandError::internal)?;

    // One listing of the destination instead of a HEAD per file.
    let names: Vec<String> = expanded.iter().map(|u| u.blob_name.clone()).collect();
    let existing = azure_blob_core::listing::existing_names(&client, &container, &names)
        .await
        .map_err(|e| transfer_err(TransferError::from(e)))?;
    Ok(expanded
        .into_iter()
        .map(|u| Item {
            exists: existing.contains(&u.blob_name),
            blob_name: u.blob_name,
            local_path: u.local_path.to_string_lossy().into_owned(),
            size: u.size,
        })
        .collect())
}

/// `blob_names` are files; `folders` are prefixes (ending in "/") downloaded
/// recursively. Paths under `dest_dir` are relative to `current_prefix`.
#[tauri::command]
pub async fn plan_download(
    state: State<'_, AppState>,
    account_id: String,
    container: String,
    current_prefix: String,
    blob_names: Vec<String>,
    blob_sizes: Vec<u64>,
    folders: Vec<String>,
    dest_dir: String,
) -> Result<Vec<Item>, CommandError> {
    let client = state.client(&account_id).await?;
    let dest = PathBuf::from(&dest_dir);

    let mut blobs: Vec<(String, u64)> = blob_names.into_iter().zip(blob_sizes.into_iter().chain(std::iter::repeat(0))).collect();
    for f in &folders {
        for b in list_all_under(&client, &container, f).await.map_err(transfer_err)? {
            if !b.name.ends_with('/') {
                blobs.push((b.name, b.size));
            }
        }
    }
    let mut items = Vec::with_capacity(blobs.len());
    for (name, size) in blobs {
        let local = local_path_for(&dest, &name, &current_prefix).map_err(transfer_err)?;
        let exists = local.exists();
        items.push(Item { blob_name: name, local_path: local.to_string_lossy().into_owned(), size, exists });
    }
    Ok(items)
}

// ---------- open (download to cache, then open) ----------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenResult {
    local_path: String,
    /// True when a download was queued; the file opens when it completes.
    downloading: bool,
    /// Opened the local copy because it has edits not uploaded yet, although
    /// the blob in Azure is newer.
    local_changes: bool,
}

/// The cached copy is current if it was written after the blob last changed.
/// Size is not compared: a copy edited locally (and not yet uploaded) is
/// kept rather than downloaded over.
fn cache_is_fresh(local: &std::path::Path, last_modified_ms: Option<i64>) -> bool {
    let (Ok(meta), Some(ms)) = (std::fs::metadata(local), last_modified_ms) else { return false };
    let Ok(written) = meta.modified() else { return false };
    let blob_changed = std::time::UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap_or(0));
    meta.is_file() && written >= blob_changed
}

fn run_after(after: &After, path: &str) -> Result<(), String> {
    match after {
        After::Open(with) => tauri_plugin_opener::open_path(path, with.as_deref()).map_err(|e| e.to_string()),
        After::QuickLook => quick_look(path),
    }
}

/// Quick Look preview via qlmanage (the window closes with Esc or Space).
#[cfg(target_os = "macos")]
fn quick_look(path: &str) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new("/usr/bin/qlmanage")
        .arg("-p")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    // Reap it when the preview closes.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// No Quick Look outside macOS: open with the default app instead.
#[cfg(not(target_os = "macos"))]
fn quick_look(path: &str) -> Result<(), String> {
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(|e| e.to_string())
}

/// Where a blob's cached copy lives: <cache root>/<account>/<container>/<blob path>.
fn cache_path(state: &AppState, settings: &SettingsState, account_id: &str, container: &str, blob_name: &str) -> Result<String, CommandError> {
    let account = state.account(account_id)?;
    let base = settings.cache_root().join(&account.account_name).join(container);
    let local = local_path_for(&base, blob_name, "").map_err(transfer_err)?;
    Ok(local.to_string_lossy().into_owned())
}

/// Running or queued download into `local`, if any.
fn active_download<'a>(jobs: &'a mut HashMap<u64, Job>, local: &str) -> Option<&'a mut Job> {
    jobs.values_mut().find(|j| {
        j.info.kind == Kind::Download && j.info.local_path == local && matches!(j.info.status, Status::Queued | Status::Running)
    })
}

/// Use the cached copy when current, otherwise download it first; then do
/// `after` (when Some) with it.
#[allow(clippy::too_many_arguments)]
fn fetch_cached(
    app: &AppHandle,
    mgr: &TransferManager,
    opened: &OpenedFiles,
    local: String,
    account_id: &str,
    container: &str,
    blob_name: &str,
    size: u64,
    last_modified_ms: Option<i64>,
    after: Option<After>,
) -> Result<OpenResult, CommandError> {
    {
        let mut jobs = mgr.jobs.lock().expect("jobs lock");
        if let Some(job) = active_download(&mut jobs, &local) {
            if after.is_some() {
                job.after = after;
                job.remote_ms = last_modified_ms;
            }
            return Ok(OpenResult { local_path: local, downloading: true, local_changes: false });
        }
    }

    let fresh = cache_is_fresh(std::path::Path::new(&local), last_modified_ms);
    // Newer in Azure, but the copy has edits not uploaded: never overwrite them.
    let local_changes = !fresh && opened.is_dirty(&local);
    if fresh || local_changes {
        if let Some(a) = &after {
            if matches!(a, After::Open(_)) {
                opened.track(&local, account_id, container, blob_name, last_modified_ms, false);
            }
            run_after(a, &local).map_err(|e| CommandError::internal(format!("Couldn't open {local}: {e}")))?;
        }
        return Ok(OpenResult { local_path: local, downloading: false, local_changes });
    }

    // Check again and queue under one lock, so two quick Opens of the same
    // blob share one download instead of both writing the same file.
    let item = Item { blob_name: blob_name.to_string(), local_path: local.clone(), size, exists: false };
    let info = {
        let mut jobs = mgr.jobs.lock().expect("jobs lock");
        if let Some(job) = active_download(&mut jobs, &local) {
            if after.is_some() {
                job.after = after;
                job.remote_ms = last_modified_ms;
            }
            return Ok(OpenResult { local_path: local, downloading: true, local_changes: false });
        }
        mgr.insert_job(&mut jobs, Kind::Download, account_id, container, &item, after, last_modified_ms)
    };
    let id = info.id;
    let _ = app.emit(EVENT, info);
    spawn_job(app.clone(), id);
    Ok(OpenResult { local_path: local, downloading: true, local_changes: false })
}

/// Open a blob with its default app (or `with_app`): opens the cached copy
/// when current, otherwise queues a download that opens it on completion.
/// Opened copies are watched; saving one offers to upload it back.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn open_blob(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: State<'_, SettingsState>,
    mgr: State<'_, TransferManager>,
    opened: State<'_, OpenedFiles>,
    account_id: String,
    container: String,
    blob_name: String,
    size: u64,
    last_modified_ms: Option<i64>,
    with_app: Option<String>,
) -> Result<OpenResult, CommandError> {
    let local = cache_path(&state, &settings, &account_id, &container, &blob_name)?;
    let after = Some(After::Open(with_app));
    fetch_cached(&app, &mgr, &opened, local, &account_id, &container, &blob_name, size, last_modified_ms, after)
}

/// Quick Look preview (macOS); like Open, via the cache.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn quick_look_blob(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: State<'_, SettingsState>,
    mgr: State<'_, TransferManager>,
    opened: State<'_, OpenedFiles>,
    account_id: String,
    container: String,
    blob_name: String,
    size: u64,
    last_modified_ms: Option<i64>,
) -> Result<OpenResult, CommandError> {
    let local = cache_path(&state, &settings, &account_id, &container, &blob_name)?;
    let after = Some(After::QuickLook);
    fetch_cached(&app, &mgr, &opened, local, &account_id, &container, &blob_name, size, last_modified_ms, after)
}

/// Queue an upload of a local file (used to save an opened file back).
pub fn queue_upload(app: &AppHandle, account_id: &str, container: &str, blob_name: &str, local_path: &str, size: u64) {
    let mgr = app.state::<TransferManager>();
    let item = Item { blob_name: blob_name.to_string(), local_path: local_path.to_string(), size, exists: true };
    let id = mgr.enqueue(app, Kind::Upload, account_id, container, &item);
    spawn_job(app.clone(), id);
}

// ---------- drag out to Finder / Explorer ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DragBlob {
    name: String,
    size: u64,
    last_modified_ms: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DragOutResult {
    /// The OS drag started (all files were cached and current).
    started: bool,
    /// Files queued for download; drag again once they finish.
    downloading: usize,
}

pub const DRAG_ENDED_EVENT: &str = "drag-out-ended";

/// Start a native drag of the blobs' cached copies. Files not cached yet are
/// downloaded instead (a drag has to hand over files that already exist).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn drag_out(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
    settings: State<'_, SettingsState>,
    mgr: State<'_, TransferManager>,
    opened: State<'_, OpenedFiles>,
    account_id: String,
    container: String,
    blobs: Vec<DragBlob>,
) -> Result<DragOutResult, CommandError> {
    let mut paths = Vec::with_capacity(blobs.len());
    let mut downloading = 0;
    for b in &blobs {
        let local = cache_path(&state, &settings, &account_id, &container, &b.name)?;
        let r = fetch_cached(&app, &mgr, &opened, local, &account_id, &container, &b.name, b.size, b.last_modified_ms, None)?;
        if r.downloading {
            downloading += 1;
        } else {
            paths.push(PathBuf::from(r.local_path));
        }
    }
    if downloading > 0 || paths.is_empty() {
        return Ok(DragOutResult { started: false, downloading });
    }

    // AppKit / OLE drags must start on the main thread. On Windows the call
    // blocks until the drop, so wait on a oneshot rather than a thread.
    let (tx, rx) = tokio::sync::oneshot::channel();
    let ended = app.clone();
    app.run_on_main_thread(move || {
        let r = drag::start_drag(
            &window,
            drag::DragItem::Files(paths),
            drag::Image::Raw(include_bytes!("../icons/64x64.png").to_vec()),
            move |_result, _pos| {
                let _ = ended.emit(DRAG_ENDED_EVENT, ());
            },
            drag::Options { skip_animatation_on_cancel_or_failure: false, mode: drag::DragMode::Copy },
        );
        let _ = tx.send(r.map_err(|e| e.to_string()));
    })
    .map_err(CommandError::internal)?;
    rx.await
        .map_err(CommandError::internal)?
        .map_err(|e| CommandError::internal(format!("Couldn't start the drag: {e}")))?;
    Ok(DragOutResult { started: true, downloading: 0 })
}

fn transfer_err(e: TransferError) -> CommandError {
    if e.is_auth() {
        return CommandError::sign_in(e.to_string());
    }
    CommandError::internal(e)
}

// ---------- queue control ----------

/// `async`: runs off the main thread (queueing a big folder emits an event
/// per file and must not freeze the window).
#[tauri::command(async)]
pub fn start_transfers(
    app: AppHandle,
    mgr: State<'_, TransferManager>,
    kind: Kind,
    account_id: String,
    container: String,
    items: Vec<Item>,
) -> Vec<u64> {
    items
        .iter()
        .map(|item| {
            let id = mgr.enqueue(&app, kind, &account_id, &container, item);
            spawn_job(app.clone(), id);
            id
        })
        .collect()
}

#[tauri::command]
pub fn cancel_transfer(app: AppHandle, mgr: State<'_, TransferManager>, id: u64) {
    let queued = {
        let jobs = mgr.jobs.lock().expect("jobs lock");
        let Some(job) = jobs.get(&id) else { return };
        job.cancel.cancel();
        job.info.status == Status::Queued
    };
    if queued {
        mgr.update(&app, id, |i| i.status = Status::Cancelled);
    }
}

#[tauri::command]
pub fn retry_transfer(app: AppHandle, mgr: State<'_, TransferManager>, id: u64) {
    {
        let mut jobs = mgr.jobs.lock().expect("jobs lock");
        let Some(job) = jobs.get_mut(&id) else { return };
        if !matches!(job.info.status, Status::Failed | Status::Cancelled) {
            return;
        }
        job.cancel = CancelToken::new();
        job.run += 1;
    }
    mgr.update(&app, id, |i| {
        i.status = Status::Queued;
        i.done = 0;
        i.error = None;
    });
    spawn_job(app, id);
}

#[tauri::command]
pub fn clear_finished(mgr: State<'_, TransferManager>) {
    mgr.jobs.lock().expect("jobs lock").retain(|_, j| matches!(j.info.status, Status::Queued | Status::Running));
}

#[tauri::command(async)]
pub fn list_transfers(mgr: State<'_, TransferManager>) -> Vec<TransferInfo> {
    let mut v: Vec<_> = mgr.jobs.lock().expect("jobs lock").values().map(|j| j.info.clone()).collect();
    v.sort_by_key(|i| i.id);
    v
}
