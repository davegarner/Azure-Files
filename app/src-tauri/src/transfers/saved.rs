//! Unfinished transfers on disk (transfers.json in the config dir), so they
//! can go on after the app was closed. What must stay secret (the address of
//! a OneDrive or SharePoint upload) goes to the OS credential store instead.

use std::{io::Write, path::Path};

use azure_blob_core::{
    secrets::{self, SecretKind},
    transfers::ResumePoint,
};
use serde::{Deserialize, Serialize};

use super::TransferInfo;

const FILE_VERSION: u32 = 1;

#[derive(Clone, Serialize, Deserialize)]
pub struct SavedJob {
    /// Names its secret; the id in `info` is only good for one run of the app.
    pub key: String,
    pub info: TransferInfo,
    pub point: Option<ResumePoint>,
    /// The resume point is in the credential store under `key`.
    #[serde(default)]
    pub point_is_secret: bool,
}

#[derive(Serialize, Deserialize)]
struct FileFormat {
    version: u32,
    transfers: Vec<SavedJob>,
}

/// A missing or unreadable file means nothing to go on with.
pub fn load(file: &Path) -> Vec<SavedJob> {
    std::fs::read(file)
        .ok()
        .and_then(|b| serde_json::from_slice::<FileFormat>(&b).ok())
        .filter(|f| f.version == FILE_VERSION)
        .map(|f| f.transfers)
        .unwrap_or_default()
}

/// Replace the file in one step, so a crash leaves the old or the new one.
pub fn store(file: &Path, transfers: Vec<SavedJob>) -> std::io::Result<()> {
    debug_assert!(transfers.iter().all(|t| !t.point.as_ref().is_some_and(ResumePoint::is_secret)));
    if transfers.is_empty() {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = file.with_extension("json.tmp");
    let mut out = std::fs::File::create(&temp)?;
    out.write_all(&serde_json::to_vec(&FileFormat { version: FILE_VERSION, transfers })?)?;
    out.sync_all()?;
    drop(out);
    std::fs::rename(temp, file)
}

/// True when it was stored; without it the transfer starts over after a restart.
pub fn store_secret(key: &str, point: &ResumePoint) -> bool {
    serde_json::to_string(point).is_ok_and(|text| secrets::set(key, SecretKind::UploadSession, &text).is_ok())
}

pub fn load_secret(key: &str) -> Option<ResumePoint> {
    serde_json::from_str(&secrets::get(key, SecretKind::UploadSession).ok()??).ok()
}

pub fn delete_secret(key: &str) {
    let _ = secrets::delete(key, SecretKind::UploadSession);
}
