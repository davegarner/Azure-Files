//! Newer versions of the app: look on the releases page, download, install
//! and restart. The address and the public key are in `tauri.conf.json`; the
//! updater refuses anything not signed for exactly the version it offers.

use std::{sync::Mutex, time::Duration};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

use crate::{error::CommandError, transfers::TransferManager};

pub const PROGRESS_EVENT: &str = "update-progress";
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
/// For the whole download, so a dead connection can't hang it for ever.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// The version offered to the user, kept until it is installed.
#[derive(Default)]
pub struct FoundUpdate(Mutex<Option<Update>>);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    version: String,
    notes: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
struct DownloadProgress {
    done: u64,
    total: Option<u64>,
}

/// The newer version for this computer, if there is one.
pub async fn check(app: &AppHandle) -> Result<Option<UpdateInfo>, CommandError> {
    let handle = app.clone();
    let updater = app
        .updater_builder()
        .timeout(CHECK_TIMEOUT)
        // Windows only: the installer ends the app without the usual exit event.
        .on_before_exit(move || {
            handle.state::<TransferManager>().close(&handle);
            handle.cleanup_before_exit();
        })
        .build()
        .map_err(check_failed)?;
    let found = for_this_computer(updater.check().await).map_err(check_failed)?;
    let info = found.as_ref().map(|u| UpdateInfo { version: u.version.clone(), notes: u.body.clone() });
    *app.state::<FoundUpdate>().0.lock().expect("update lock") = found;
    Ok(info)
}

/// Download and install the version found by [`check`], then restart. Returns
/// only if that fails; the app is then unchanged and it can be tried again.
pub async fn install(app: &AppHandle) -> Result<(), CommandError> {
    let state = app.state::<FoundUpdate>();
    let taken = state.0.lock().expect("update lock").take();
    let Some(mut update) = taken else {
        return Err(CommandError::invalid("There is no update to install. Check for updates again."));
    };
    update.timeout = Some(DOWNLOAD_TIMEOUT);
    let result = download_and_install(app, update.clone()).await;
    if result.is_err() {
        *state.0.lock().expect("update lock") = Some(update);
    }
    result.map_err(|e| CommandError::internal(format!("The update could not be installed: {e}")))?;
    // The usual exit: unfinished transfers are saved and come back paused.
    app.request_restart();
    Ok(())
}

async fn download_and_install(app: &AppHandle, update: Update) -> Result<(), Error> {
    let mut done = 0;
    let mut shown = None;
    let bytes = update
        .download(
            |chunk, total| {
                done += chunk as u64;
                // One event per percent, not per piece.
                let step = total.filter(|t| *t > 0).map_or(done >> 20, |t| done * 100 / t);
                if shown.replace(step) != Some(step) {
                    let _ = app.emit(PROGRESS_EVENT, DownloadProgress { done, total });
                }
            },
            || {},
        )
        .await?;
    // Unpacks files, and may wait for an administrator password.
    tauri::async_runtime::spawn_blocking(move || update.install(bytes)).await?
}

/// A release without a build for this kind of computer is not an update for it.
fn for_this_computer<T>(found: Result<Option<T>, Error>) -> Result<Option<T>, Error> {
    match found {
        Err(Error::TargetNotFound(_) | Error::TargetsNotFound(_)) => Ok(None),
        other => other,
    }
}

fn check_failed(e: Error) -> CommandError {
    CommandError::internal(match e {
        Error::Reqwest(_) => "Could not reach the releases page. Check your internet connection and try again.".into(),
        Error::ReleaseNotFound => "The latest release has no update information.".into(),
        e => format!("Could not check for updates: {e}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_for_other_computers_only_is_no_update() {
        let targets = vec!["windows-x86_64".to_string()];
        assert!(matches!(for_this_computer::<()>(Err(Error::TargetsNotFound(targets))), Ok(None)));
        assert!(matches!(for_this_computer(Ok(Some(1))), Ok(Some(1))));
        assert!(for_this_computer::<()>(Err(Error::ReleaseNotFound)).is_err());
    }
}
