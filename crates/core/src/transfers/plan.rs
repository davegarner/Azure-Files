//! What a transfer will do, worked out before anything is queued: which files
//! it covers, where each goes, and which destinations already exist.
//!
//! Local paths built from blob names are sanitised so a blob called
//! `../../x` can never escape the chosen download folder.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    listing::{existing_names, list_flat},
    storage::{BlobEntry, Storage, TransferError},
};

/// One file to transfer, as planned here and confirmed by the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferItem {
    pub blob_name: String,
    pub local_path: String,
    pub size: u64,
    /// Destination already exists (blob for uploads, file for downloads).
    #[serde(default)]
    pub exists: bool,
}

/// Plan uploading `paths` (files, and folders recursively) under `prefix`.
pub async fn plan_upload(
    s: &dyn Storage,
    container: &str,
    prefix: String,
    paths: Vec<PathBuf>,
) -> Result<Vec<TransferItem>, TransferError> {
    let expanded = tokio::task::spawn_blocking(move || expand_uploads(&paths, &prefix))
        .await
        .map_err(|e| TransferError::Io { path: PathBuf::new(), source: std::io::Error::other(e) })??;

    // One listing of the destination instead of a HEAD per file.
    let names: Vec<String> = expanded.iter().map(|u| u.blob_name.clone()).collect();
    let existing = existing_names(s, container, &names).await?;
    Ok(expanded
        .into_iter()
        .map(|u| TransferItem {
            exists: existing.contains(&u.blob_name),
            blob_name: u.blob_name,
            local_path: u.local_path.to_string_lossy().into_owned(),
            size: u.size,
        })
        .collect())
}

/// Plan downloading `files` (name and size) and everything under `folders`
/// (prefixes ending in "/") into `dest_dir`, at paths relative to
/// `current_prefix`.
pub async fn plan_download(
    s: &dyn Storage,
    container: &str,
    current_prefix: &str,
    files: Vec<(String, u64)>,
    folders: &[String],
    dest_dir: &Path,
) -> Result<Vec<TransferItem>, TransferError> {
    let mut blobs = files;
    for f in folders {
        for b in list_all_under(s, container, f).await? {
            if !b.name.ends_with('/') {
                blobs.push((b.name, b.size));
            }
        }
    }
    let mut items = Vec::with_capacity(blobs.len());
    for (name, size) in blobs {
        let local = local_path_for(dest_dir, &name, current_prefix)?;
        let exists = local.exists();
        items.push(TransferItem { blob_name: name, local_path: local.to_string_lossy().into_owned(), size, exists });
    }
    Ok(items)
}

/// Every file blob under `prefix` (recursive, flat), for folder downloads.
/// Hierarchical-namespace directory entries are skipped: they are folders,
/// not files.
pub async fn list_all_under(s: &dyn Storage, container: &str, prefix: &str) -> Result<Vec<BlobEntry>, TransferError> {
    let all = list_flat(s, container, prefix, false).await?;
    Ok(all.into_iter().filter(|b| !b.is_directory).collect())
}

/// A local file to upload and the blob name it maps to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadItem {
    pub local_path: PathBuf,
    pub blob_name: String,
    pub size: u64,
}

/// Expand files and folders (recursively) into upload items under `prefix`.
/// A folder `C:\x\Photos` uploads as `<prefix>Photos/...`.
pub fn expand_uploads(paths: &[PathBuf], prefix: &str) -> Result<Vec<UploadItem>, TransferError> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<UploadItem>, prefix: &str) -> Result<(), TransferError> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(TransferError::io(dir))?
            .collect::<Result<_, _>>()
            .map_err(TransferError::io(dir))?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let ft = e.file_type().map_err(TransferError::io(&p))?;
            if ft.is_symlink() {
                continue; // avoid cycles and surprising uploads
            } else if ft.is_dir() {
                walk(&p, &format!("{rel}{name}/"), out, prefix)?;
            } else {
                let size = e.metadata().map_err(TransferError::io(&p))?.len();
                out.push(UploadItem { local_path: p, blob_name: format!("{prefix}{rel}{name}"), size });
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    for p in paths {
        let meta = std::fs::symlink_metadata(p).map_err(TransferError::io(p))?;
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if meta.is_dir() {
            walk(p, &format!("{name}/"), &mut out, prefix)?;
        } else if meta.is_file() {
            out.push(UploadItem { local_path: p.clone(), blob_name: format!("{prefix}{name}"), size: meta.len() });
        }
    }
    Ok(out)
}

/// Map a blob name to a path inside `dest_dir`, dropping `strip_prefix`.
/// Rejects names that would escape `dest_dir`; replaces characters invalid
/// on Windows.
pub fn local_path_for(dest_dir: &Path, blob_name: &str, strip_prefix: &str) -> Result<PathBuf, TransferError> {
    let rel = blob_name.strip_prefix(strip_prefix).unwrap_or(blob_name);
    let mut out = dest_dir.to_path_buf();
    let mut any = false;
    for seg in rel.split('/').filter(|s| !s.is_empty()) {
        let cleaned: String = seg
            .chars()
            .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c })
            .collect();
        let mut cleaned = cleaned.trim_end_matches([' ', '.']).to_string();
        if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
            return Err(TransferError::UnsafeName(blob_name.to_string()));
        }
        // Windows device names (CON, NUL, COM1.txt, ...) would open a device.
        let stem = cleaned.split('.').next().unwrap_or("").to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.len() == 4
                && stem.as_bytes()[3].is_ascii_digit()
                && stem.as_bytes()[3] != b'0');
        if reserved {
            cleaned.insert(0, '_');
        }
        // Must be a single normal component.
        let mut comps = Path::new(&cleaned).components();
        if !matches!((comps.next(), comps.next()), (Some(Component::Normal(_)), None)) {
            return Err(TransferError::UnsafeName(blob_name.to_string()));
        }
        out.push(cleaned);
        any = true;
    }
    if !any {
        return Err(TransferError::UnsafeName(blob_name.to_string()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_paths_are_confined() {
        let d = Path::new("dl");
        assert_eq!(local_path_for(d, "photos/2024/a.jpg", "photos/").unwrap(), d.join("2024").join("a.jpg"));
        assert_eq!(local_path_for(d, "a.jpg", "").unwrap(), d.join("a.jpg"));
        assert_eq!(local_path_for(d, "x/what?.txt", "").unwrap(), d.join("x").join("what_.txt"));
        assert_eq!(local_path_for(d, "a//b", "").unwrap(), d.join("a").join("b"));
        // ':' is replaced, so a drive-like name is just a file name.
        assert_eq!(local_path_for(d, "C:", "").unwrap(), d.join("C_"));
        // Windows device names are prefixed.
        assert_eq!(local_path_for(d, "x/CON", "").unwrap(), d.join("x").join("_CON"));
        assert_eq!(local_path_for(d, "com1.txt", "").unwrap(), d.join("_com1.txt"));
        assert_eq!(local_path_for(d, "COM10.txt", "").unwrap(), d.join("COM10.txt"));
        assert_eq!(local_path_for(d, "console.log", "").unwrap(), d.join("console.log"));
        for bad in ["../evil", "a/../../evil", "./x/..", "", "/", "..", "a/..."] {
            assert!(local_path_for(d, bad, "").is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn expand_uploads_walks_folders() {
        let root = std::env::temp_dir().join(format!("abc-expand-{}", crate::accounts::new_account_id()));
        std::fs::create_dir_all(root.join("Photos/2024")).unwrap();
        std::fs::write(root.join("Photos/a.txt"), b"aa").unwrap();
        std::fs::write(root.join("Photos/2024/b.txt"), b"bbb").unwrap();
        std::fs::write(root.join("single.txt"), b"s").unwrap();

        let items = expand_uploads(&[root.join("Photos"), root.join("single.txt")], "docs/").unwrap();
        let names: Vec<_> = items.iter().map(|i| (i.blob_name.as_str(), i.size)).collect();
        assert_eq!(names, vec![("docs/Photos/2024/b.txt", 3), ("docs/Photos/a.txt", 2), ("docs/single.txt", 1)]);
        let _ = std::fs::remove_dir_all(root);
    }


}
