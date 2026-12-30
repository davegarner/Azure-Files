//! App settings (settings.json in the config dir), and the local cache used
//! when a blob is opened with its default app.

use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};
use crate::error::CommandError;

/// Subfolder created inside a user-chosen cache folder. Clearing the cache
/// only ever deletes this folder, never the user's own files around it.
const CUSTOM_SUBDIR: &str = "Azure Blob Client";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    /// Folder chosen by the user; None = system cache location.
    cache_dir: Option<PathBuf>,
    /// Look for a newer version of the app by itself.
    check_updates: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { cache_dir: None, check_updates: true }
    }
}

pub struct SettingsState {
    file: PathBuf,
    default_cache: PathBuf,
    settings: Mutex<Settings>,
}

impl SettingsState {
    /// A missing or unreadable settings file falls back to defaults.
    pub fn load(file: PathBuf, default_cache: PathBuf) -> Self {
        let settings = std::fs::read_to_string(&file)
            .ok()
            .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
            .unwrap_or_default();
        Self { file, default_cache, settings: Mutex::new(settings) }
    }

    /// Root folder for cached copies of opened blobs.
    pub fn cache_root(&self) -> PathBuf {
        match &self.settings.lock().expect("settings lock").cache_dir {
            Some(dir) => dir.join(CUSTOM_SUBDIR),
            None => self.default_cache.clone(),
        }
    }

    /// Set the cache folder; None returns to the system location. Cached files
    /// in the old location are left in place (Clear cache removes them first).
    pub fn set_cache_dir(&self, dir: Option<String>) -> Result<(), CommandError> {
        let dir = match dir.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()) {
            None => None,
            Some(d) => {
                let p = PathBuf::from(d);
                if !p.is_absolute() {
                    return Err(CommandError::invalid("Choose a full folder path."));
                }
                if !p.is_dir() {
                    return Err(CommandError::invalid(format!("{} is not a folder.", p.display())));
                }
                // Prove we can write there before saving the setting.
                let sub = p.join(CUSTOM_SUBDIR);
                std::fs::create_dir_all(&sub)
                    .map_err(|e| CommandError::invalid(format!("Can't write to {}: {e}", p.display())))?;
                Some(p)
            }
        };
        self.change(|s| s.cache_dir = dir)
    }

    pub fn checks_for_updates(&self) -> bool {
        self.settings.lock().expect("settings lock").check_updates
    }

    pub fn set_check_updates(&self, on: bool) -> Result<(), CommandError> {
        self.change(|s| s.check_updates = on)
    }

    /// Save the changed settings, then use them.
    fn change(&self, f: impl FnOnce(&mut Settings)) -> Result<(), CommandError> {
        let mut settings = self.settings.lock().expect("settings lock");
        let mut new = settings.clone();
        f(&mut new);
        self.save(&new)?;
        *settings = new;
        Ok(())
    }

    /// Delete every cached copy in the current cache location.
    pub async fn clear_cache(&self) -> Result<(), CommandError> {
        let root = self.cache_root();
        match blocking(move || std::fs::remove_dir_all(&root)).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            // A file still open in another app (Windows) keeps part of the cache.
            Err(e) => Err(CommandError::internal(format!("Some cached files could not be deleted (still open?): {e}"))),
        }
    }

    /// Settings as shown in the dialog; measures the cache.
    pub async fn view(&self) -> SettingsView {
        let root = self.cache_root();
        let custom = self.settings.lock().expect("settings lock").cache_dir.clone();
        // Walks the whole cache folder, which may be large or on a network drive.
        let walk_root = root.clone();
        let cache_bytes = blocking(move || dir_size(&walk_root)).await;
        SettingsView {
            cache_bytes,
            check_updates: self.checks_for_updates(),
            cache_root: root.to_string_lossy().into_owned(),
            custom_cache_dir: custom.map(|p| p.to_string_lossy().into_owned()),
            default_cache_dir: self.default_cache.to_string_lossy().into_owned(),
        }
    }

    fn save(&self, s: &Settings) -> Result<(), CommandError> {
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(CommandError::internal)?;
        }
        let json = serde_json::to_string_pretty(s).map_err(CommandError::internal)?;
        std::fs::write(&self.file, json).map_err(|e| CommandError::internal(format!("could not save settings: {e}")))
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    /// Where opened files are cached right now.
    cache_root: String,
    /// The folder the user chose, if any (cache_root is inside it).
    custom_cache_dir: Option<String>,
    default_cache_dir: String,
    /// Bytes currently used by the cache.
    cache_bytes: u64,
    check_updates: bool,
}

fn dir_size(p: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(p) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// Run blocking file-system work off the async worker threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tauri::async_runtime::spawn_blocking(f).await.expect("blocking task panicked")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_setting_changes_without_touching_the_others() {
        let dir = std::env::temp_dir().join(format!("abc-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        let load = || SettingsState::load(file.clone(), dir.join("cache"));

        // Written by a version that had no such setting: updates are on.
        std::fs::write(&file, r#"{"cacheDir":null}"#).unwrap();
        assert!(load().checks_for_updates());

        load().set_check_updates(false).unwrap();
        load().set_cache_dir(Some(dir.to_string_lossy().into_owned())).unwrap();
        assert!(!load().checks_for_updates());
        load().set_check_updates(true).unwrap();
        assert_eq!(load().cache_root(), dir.join(CUSTOM_SUBDIR));

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
