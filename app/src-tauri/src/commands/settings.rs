//! Tauri commands for the Settings dialog.

use tauri::State;

use crate::{
    error::CommandError,
    files::{
        settings::{SettingsState, SettingsView},
        watch::OpenedFiles,
    },
};

#[tauri::command]
pub async fn get_settings(settings: State<'_, SettingsState>) -> Result<SettingsView, CommandError> {
    Ok(settings.view().await)
}

#[tauri::command]
pub async fn set_cache_dir(settings: State<'_, SettingsState>, dir: Option<String>) -> Result<SettingsView, CommandError> {
    settings.set_cache_dir(dir)?;
    Ok(settings.view().await)
}

#[tauri::command]
pub async fn clear_cache(
    settings: State<'_, SettingsState>,
    opened: State<'_, OpenedFiles>,
) -> Result<SettingsView, CommandError> {
    opened.clear();
    settings.clear_cache().await?;
    Ok(settings.view().await)
}

/// Bytes per second; `None` = no limit.
#[tauri::command]
pub async fn set_speed_limits(
    settings: State<'_, SettingsState>,
    upload: Option<u64>,
    download: Option<u64>,
) -> Result<SettingsView, CommandError> {
    settings.set_speed_limits(upload, download)?;
    Ok(settings.view().await)
}

#[tauri::command]
pub async fn set_notify_when_done(settings: State<'_, SettingsState>, on: bool) -> Result<SettingsView, CommandError> {
    settings.set_notify_when_done(on)?;
    Ok(settings.view().await)
}

#[tauri::command]
pub async fn set_check_updates(settings: State<'_, SettingsState>, on: bool) -> Result<SettingsView, CommandError> {
    settings.set_check_updates(on)?;
    Ok(settings.view().await)
}
