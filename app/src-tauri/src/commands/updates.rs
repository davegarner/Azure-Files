//! Tauri commands for updating the app.

use tauri::{AppHandle, State};

use crate::{
    error::CommandError,
    files::settings::SettingsState,
    updates::{self, UpdateInfo},
};

/// `automatic` = not asked for by the user: does nothing when they turned it
/// off, or while developing.
#[tauri::command]
pub async fn check_for_update(
    app: AppHandle,
    settings: State<'_, SettingsState>,
    automatic: bool,
) -> Result<Option<UpdateInfo>, CommandError> {
    if automatic && (tauri::is_dev() || !settings.checks_for_updates()) {
        return Ok(None);
    }
    updates::check(&app).await
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), CommandError> {
    updates::install(&app).await
}
