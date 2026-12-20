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
    self as core_tx, blob_exists, download_blob, expand_uploads, list_all_under, local_path_for, upload_file,
    CancelToken, TransferError,
};
use futures::{StreamExt, TryStreamExt};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Semaphore;

use crate::{
    settings::SettingsState,
    state::{client_for, AppState, CommandError},
};

const MAX_CONCURRENT: usize = 4;
const EXISTS_CHECKS_IN_FLIGHT: usize = 8;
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

struct Job {
    info: TransferInfo,
    cancel: CancelToken,
    /// Open the downloaded file when the job completes (double-click Open).
    open_after: bool,
    /// App to open it with; None = system default.
    open_with: Option<String>,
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
        self.jobs
            .lock()
            .expect("jobs lock")
            .insert(id, Job { info: info.clone(), cancel: CancelToken::new(), open_after: false, open_with: None });
        let _ = app.emit(EVENT, info);
        id
    }
}

fn spawn_job(app: AppHandle, id: u64) {
    tauri::async_runtime::spawn(async move {
        let mgr = app.state::<TransferManager>();
        let state = app.state::<AppState>();
        let Ok(_permit) = mgr.slots.clone().acquire_owned().await else { return };

        let (info, cancel) = {
            let jobs = mgr.jobs.lock().expect("jobs lock");
            let Some(job) = jobs.get(&id) else { return };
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
            let account = state.account(&info.account_id).map_err(|e| e.message().to_string())?;
            let client = client_for(&state, &account).await.map_err(|e| e.message().to_string())?;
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
        // Read the flags now: Open may have been requested while downloading.
        let open_error = match &result {
            Ok(_) => {
                let open = {
                    let jobs = mgr.jobs.lock().expect("jobs lock");
                    jobs.get(&id).filter(|j| j.open_after).map(|j| j.open_with.clone())
                };
                open.and_then(|with| {
                    tauri_plugin_opener::open_path(&info.local_path, with.as_deref())
                        .err()
                        .map(|e| format!("Downloaded, but couldn't open it: {e}"))
                })
            }
            Err(_) => None,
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
    let account = state.account(&account_id)?;
    let client = client_for(&state, &account).await?;
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let expanded = tauri::async_runtime::spawn_blocking(move || expand_uploads(&paths, &prefix))
        .await
        .map_err(CommandError::internal)?
        .map_err(CommandError::internal)?;

    let client_ref = &client;
    let container_ref = &container;
    futures::stream::iter(expanded)
        .map(|u| async move {
            let exists = blob_exists(client_ref, container_ref, &u.blob_name).await?;
            Ok::<_, TransferError>(Item {
                blob_name: u.blob_name,
                local_path: u.local_path.to_string_lossy().into_owned(),
                size: u.size,
                exists,
            })
        })
        .buffered(EXISTS_CHECKS_IN_FLIGHT)
        .try_collect()
        .await
        .map_err(transfer_err)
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
    let account = state.account(&account_id)?;
    let client = client_for(&state, &account).await?;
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
}

/// The cached copy is current if it has the blob's size and was written
/// after the blob last changed.
fn cache_is_fresh(local: &std::path::Path, size: u64, last_modified_ms: Option<i64>) -> bool {
    let (Ok(meta), Some(ms)) = (std::fs::metadata(local), last_modified_ms) else { return false };
    let Ok(written) = meta.modified() else { return false };
    let blob_changed = std::time::UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap_or(0));
    meta.is_file() && meta.len() == size && written >= blob_changed
}

/// Open a blob with its default app (or `with_app`): opens the cached copy
/// when current, otherwise queues a download that opens it on completion.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn open_blob(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: State<'_, SettingsState>,
    mgr: State<'_, TransferManager>,
    account_id: String,
    container: String,
    blob_name: String,
    size: u64,
    last_modified_ms: Option<i64>,
    with_app: Option<String>,
) -> Result<OpenResult, CommandError> {
    let account = state.account(&account_id)?;
    let base = settings.cache_root().join(&account.account_name).join(&container);
    let local = local_path_for(&base, &blob_name, "").map_err(transfer_err)?;
    let local_str = local.to_string_lossy().into_owned();

    // Already downloading this file: just ask for it to open when done.
    {
        let mut jobs = mgr.jobs.lock().expect("jobs lock");
        if let Some(job) = jobs.values_mut().find(|j| {
            j.info.kind == Kind::Download
                && j.info.local_path == local_str
                && matches!(j.info.status, Status::Queued | Status::Running)
        }) {
            job.open_after = true;
            job.open_with = with_app;
            return Ok(OpenResult { local_path: local_str, downloading: true });
        }
    }

    if cache_is_fresh(&local, size, last_modified_ms) {
        tauri_plugin_opener::open_path(&local_str, with_app.as_deref())
            .map_err(|e| CommandError::internal(format!("Couldn't open {}: {e}", local.display())))?;
        return Ok(OpenResult { local_path: local_str, downloading: false });
    }

    let item = Item { blob_name, local_path: local_str.clone(), size, exists: false };
    let id = mgr.enqueue(&app, Kind::Download, &account_id, &container, &item);
    if let Some(job) = mgr.jobs.lock().expect("jobs lock").get_mut(&id) {
        job.open_after = true;
        job.open_with = with_app;
    }
    spawn_job(app, id);
    Ok(OpenResult { local_path: local_str, downloading: true })
}

fn transfer_err(e: TransferError) -> CommandError {
    if e.is_auth() {
        return CommandError::sign_in(e.to_string());
    }
    CommandError::internal(e)
}

// ---------- queue control ----------

#[tauri::command]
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

#[tauri::command]
pub fn list_transfers(mgr: State<'_, TransferManager>) -> Vec<TransferInfo> {
    let mut v: Vec<_> = mgr.jobs.lock().expect("jobs lock").values().map(|j| j.info.clone()).collect();
    v.sort_by_key(|i| i.id);
    v
}
