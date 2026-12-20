//! Files opened from the app are watched (polled) in the cache; when one is
//! saved, the UI is told so it can offer to upload the change back.

use std::{
    collections::HashMap,
    path::Path,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::state::{client_for, AppState, CommandError};

const POLL_EVERY: Duration = Duration::from_secs(2);
pub const EVENT: &str = "opened-file-changed";

/// Modified time and size: what a save changes.
type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

struct Opened {
    account_id: String,
    container: String,
    blob_name: String,
    /// Blob last-modified when the copy was taken (or last uploaded).
    remote_ms: Option<i64>,
    /// State when the copy last matched the blob (downloaded or uploaded).
    clean: Option<Stamp>,
    /// State already reported (or the state when opened).
    baseline: Option<Stamp>,
    /// Changed state seen once; reported when seen unchanged on the next poll
    /// (so a save still being written isn't uploaded half-done).
    pending: Option<Stamp>,
}

#[derive(Default)]
pub struct OpenedFiles {
    map: Mutex<HashMap<String, Opened>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    local_path: String,
    account_id: String,
    container: String,
    blob_name: String,
    size: u64,
}

impl OpenedFiles {
    /// Start watching `local`. `fresh_copy`: it was just downloaded, so it
    /// matches the blob. Otherwise an already-watched file keeps its state,
    /// so changes not yet uploaded are still known.
    pub fn track(
        &self,
        local: &str,
        account_id: &str,
        container: &str,
        blob_name: &str,
        remote_ms: Option<i64>,
        fresh_copy: bool,
    ) {
        let mut map = self.map.lock().expect("opened lock");
        if !fresh_copy && map.contains_key(local) {
            return;
        }
        let now = stamp(Path::new(local));
        map.insert(
            local.to_string(),
            Opened {
                account_id: account_id.to_string(),
                container: container.to_string(),
                blob_name: blob_name.to_string(),
                remote_ms,
                // Not watched before and not just downloaded: unknown whether
                // it matches the blob, so treat its current state as clean.
                clean: now,
                baseline: now,
                pending: None,
            },
        );
    }

    pub fn is_tracked(&self, local: &str) -> bool {
        self.map.lock().expect("opened lock").contains_key(local)
    }

    /// Watched and changed since it last matched the blob.
    pub fn is_dirty(&self, local: &str) -> bool {
        let map = self.map.lock().expect("opened lock");
        map.get(local).is_some_and(|o| stamp(Path::new(local)) != o.clean)
    }

    /// After an upload: the copy now matches the blob. Its modified time is
    /// set to now so the cache counts as current for the next Open.
    pub fn mark_uploaded(&self, local: &str, remote_ms: Option<i64>) {
        if let Ok(f) = std::fs::File::options().write(true).open(local) {
            let _ = f.set_modified(SystemTime::now());
        }
        let mut map = self.map.lock().expect("opened lock");
        if let Some(o) = map.get_mut(local) {
            o.remote_ms = remote_ms.or(o.remote_ms);
            o.baseline = stamp(Path::new(local));
            o.clean = o.baseline;
            o.pending = None;
        }
    }

    pub fn clear(&self) {
        self.map.lock().expect("opened lock").clear();
    }

    /// One poll: files changed and stable since the last poll; deleted files
    /// stop being watched.
    fn poll(&self) -> Vec<ChangedFile> {
        let mut out = Vec::new();
        let mut map = self.map.lock().expect("opened lock");
        map.retain(|path, o| {
            let Some(now) = stamp(Path::new(path)) else { return false };
            if Some(now) == o.baseline {
                o.pending = None;
            } else if Some(now) == o.pending {
                o.baseline = Some(now);
                o.pending = None;
                out.push(ChangedFile {
                    local_path: path.clone(),
                    account_id: o.account_id.clone(),
                    container: o.container.clone(),
                    blob_name: o.blob_name.clone(),
                    size: now.1,
                });
            } else {
                o.pending = Some(now);
            }
            true
        });
        out
    }
}

pub fn start_watcher(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(POLL_EVERY).await;
            for changed in app.state::<OpenedFiles>().poll() {
                let _ = app.emit(EVENT, changed);
            }
        }
    });
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveBackResult {
    /// Upload queued.
    queued: bool,
    /// Not queued: the blob changed in Azure after the copy was taken
    /// (its new last-modified time). Call again with `force` to overwrite.
    remote_changed_ms: Option<i64>,
}

/// Upload a watched file back to its blob.
#[tauri::command]
pub async fn save_back(
    app: AppHandle,
    state: State<'_, AppState>,
    opened: State<'_, OpenedFiles>,
    local_path: String,
    force: bool,
) -> Result<SaveBackResult, CommandError> {
    let (account_id, container, blob_name, remote_ms) = {
        let map = opened.map.lock().expect("opened lock");
        let o = map
            .get(&local_path)
            .ok_or_else(|| CommandError::invalid("This file is no longer being watched; open it again from the app."))?;
        (o.account_id.clone(), o.container.clone(), o.blob_name.clone(), o.remote_ms)
    };
    let size = std::fs::metadata(&local_path)
        .map_err(|e| CommandError::invalid(format!("Can't read {local_path}: {e}")))?
        .len();

    if !force {
        let account = state.account(&account_id)?;
        let client = client_for(&state, &account).await?;
        match azure_blob_core::ops::blob_properties(&client, &container, &blob_name).await {
            Ok(p) => {
                // 1 s slack: listing times and header times are rounded differently.
                if let (Some(now), Some(then)) = (p.last_modified_ms, remote_ms) {
                    if now > then + 1000 {
                        return Ok(SaveBackResult { queued: false, remote_changed_ms: Some(now) });
                    }
                }
            }
            // Deleted in Azure meanwhile: uploading recreates it.
            Err(e) if e.http_status() == Some(azure_blob_core::StatusCode::NotFound) => {}
            Err(e) => return Err(CommandError::storage(e)),
        }
    }

    crate::transfers::queue_upload(&app, &account_id, &container, &blob_name, &local_path, size);
    Ok(SaveBackResult { queued: true, remote_changed_ms: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_a_save_once_after_it_settles() {
        let dir = std::env::temp_dir().join(format!("abc-watch-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("doc.txt");
        std::fs::write(&file, "v1").unwrap();
        let path = file.to_string_lossy().into_owned();

        let w = OpenedFiles::default();
        w.track(&path, "acct", "c", "doc.txt", Some(0), true);
        assert!(w.poll().is_empty(), "unchanged file is not reported");
        assert!(!w.is_dirty(&path));

        std::fs::write(&file, "version two").unwrap();
        assert!(w.poll().is_empty(), "first sight of a change waits for it to settle");
        let changed = w.poll();
        assert_eq!(changed.len(), 1, "settled change is reported");
        assert_eq!(changed[0].size, 11);
        assert!(w.poll().is_empty(), "reported once only");
        assert!(w.is_dirty(&path), "still differs from the blob until uploaded");

        w.mark_uploaded(&path, Some(1));
        assert!(!w.is_dirty(&path));
        assert!(w.poll().is_empty(), "upload's timestamp change is not a save");

        std::fs::remove_file(&file).unwrap();
        assert!(w.poll().is_empty());
        assert!(!w.is_tracked(&path), "deleted file stops being watched");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
