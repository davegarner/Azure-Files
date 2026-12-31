//! The disks of this computer, as a [`Storage`] to browse and to copy from and
//! to. Its "containers" are the user's folders and the drives.
//!
//! Read-only: nothing here changes, renames or deletes a file. Files arrive
//! as ordinary downloads to the path [`Storage::local_path`] gives, and leave
//! as ordinary uploads from it (see `transfers::between::route`).

use std::{
    fs::Metadata,
    io::{self, SeekFrom},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use bytes::Bytes;
use futures::StreamExt;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::upload::guess_content_type;
use crate::{
    storage::{
        BlobEntry, BlobProperties, CancelToken, ContinueFrom, Download, ErrorKind, Features, ListPage, ProgressFn, Result, SessionSlot,
        Storage, StorageError, TransferError,
    },
    sync::ignored,
    transfers::plan::local_path_for,
};

/// Shown as the tier of a file whose content is only in iCloud, OneDrive etc.:
/// reading it makes the system download it. The UI goes by this text.
const ONLINE_ONLY: &str = "Online only";
/// Files per page of a recursive listing.
const FLAT_PAGE: usize = 5000;
const READ_SIZE: usize = 256 * 1024;
/// Tells a drive from a folder of the same name.
const DRIVE_SUFFIX: &str = " (drive)";

pub struct LocalDisk {
    /// Name shown, and where it is.
    folders: Vec<(String, PathBuf)>,
    drives: bool,
}

impl LocalDisk {
    /// Shows `folders`, and with `drives` every drive that is connected.
    pub fn new(folders: Vec<(String, PathBuf)>, drives: bool) -> Self {
        Self { folders, drives }
    }

    fn roots(&self) -> Vec<String> {
        let mut out: Vec<String> = self.folders.iter().map(|(name, _)| name.clone()).collect();
        if self.drives {
            for d in drives::names() {
                out.push(if out.contains(&d) { format!("{d}{DRIVE_SUFFIX}") } else { d });
            }
        }
        out
    }

    fn root(&self, container: &str) -> Result<PathBuf> {
        if let Some((_, path)) = self.folders.iter().find(|(name, _)| name == container) {
            return Ok(path.clone());
        }
        let name = container.strip_suffix(DRIVE_SUFFIX).unwrap_or(container);
        (self.drives && is_plain(name))
            .then(|| drives::path(name))
            .flatten()
            .ok_or_else(|| StorageError::new(ErrorKind::NotFound, format!("{container} is not connected to this computer")))
    }

    /// Where `name` is. It can't lead out of `container`, other than through
    /// links the user has there.
    fn path(&self, container: &str, name: &str) -> Result<PathBuf> {
        let mut out = self.root(container)?;
        let name = name.strip_suffix('/').unwrap_or(name);
        if name.is_empty() {
            return Ok(out);
        }
        for part in name.split('/') {
            // Windows gives a meaning to some names, such as "a:b" and "CON".
            let special = cfg!(windows) && local_path_for(Path::new(""), part, "").ok().as_deref() != Some(Path::new(part));
            if !is_plain(part) || special {
                return Err(StorageError::other(format!("{name} can't be the name of a file on this computer")));
            }
            out.push(part);
        }
        Ok(out)
    }
}

/// One ordinary part of a path.
fn is_plain(part: &str) -> bool {
    let mut parts = Path::new(part).components();
    !part.contains(['/', '\0']) && matches!((parts.next(), parts.next()), (Some(Component::Normal(p)), None) if p == part)
}

#[cfg(target_os = "macos")]
mod drives {
    use std::path::{Path, PathBuf};

    pub fn names() -> Vec<String> {
        let Ok(entries) = std::fs::read_dir("/Volumes") else { return Vec::new() };
        let mut out: Vec<String> = entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| !n.starts_with('.') && !n.starts_with("com.apple."))
            .collect();
        out.sort_by_key(|n| n.to_lowercase());
        out
    }

    pub fn path(name: &str) -> Option<PathBuf> {
        let path = Path::new("/Volumes").join(name);
        // The start-up disk is a link to "/".
        match std::fs::read_link(&path) {
            Ok(target) => Some(target),
            Err(_) => path.is_dir().then_some(path),
        }
    }
}

#[cfg(windows)]
mod drives {
    use std::path::PathBuf;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
    }

    pub fn names() -> Vec<String> {
        // SAFETY: takes nothing and only returns a bit per drive letter.
        let bits = unsafe { GetLogicalDrives() };
        (0..26u8).filter(|i| bits & (1 << i) != 0).map(|i| format!("Drive {}", (b'A' + i) as char)).collect()
    }

    pub fn path(name: &str) -> Option<PathBuf> {
        let mut letters = name.strip_prefix("Drive ")?.chars();
        match (letters.next(), letters.next()) {
            (Some(c), None) if c.is_ascii_uppercase() => Some(PathBuf::from(format!("{c}:\\"))),
            _ => None,
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod drives {
    use std::path::PathBuf;

    pub fn names() -> Vec<String> {
        vec!["File system".into()]
    }

    pub fn path(name: &str) -> Option<PathBuf> {
        (name == "File system").then(|| PathBuf::from("/"))
    }
}

// ---------- what the system says about a file ----------

/// The system's own flags: not shown to users; content is not on this computer.
#[cfg(target_os = "macos")]
fn flags(m: &Metadata) -> (bool, bool) {
    use std::os::macos::fs::MetadataExt;
    const UF_HIDDEN: u32 = 0x8000;
    const SF_DATALESS: u32 = 0x4000_0000;
    (m.st_flags() & UF_HIDDEN != 0, m.st_flags() & SF_DATALESS != 0)
}

#[cfg(windows)]
fn flags(m: &Metadata) -> (bool, bool) {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    /// Offline, recall on open, recall on data access.
    const ONLINE: u32 = 0x1000 | 0x4_0000 | 0x40_0000;
    (m.file_attributes() & HIDDEN != 0, m.file_attributes() & ONLINE != 0)
}

#[cfg(not(any(target_os = "macos", windows)))]
fn flags(_: &Metadata) -> (bool, bool) {
    (false, false)
}

fn ms(t: io::Result<SystemTime>) -> Option<i64> {
    i64::try_from(t.ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

fn content_type(name: &str) -> Option<String> {
    Some(guess_content_type(Path::new(name))).filter(|t| *t != "application/octet-stream").map(str::to_owned)
}

fn tier(m: &Metadata) -> Option<String> {
    flags(m).1.then(|| ONLINE_ONLY.to_owned())
}

fn entry(name: String, m: &Metadata) -> BlobEntry {
    BlobEntry {
        size: m.len(),
        last_modified_ms: ms(m.modified()),
        content_type: content_type(&name),
        access_tier: tier(m),
        deleted: false,
        remaining_retention_days: None,
        is_directory: false,
        name,
    }
}

/// Changes when the file does.
fn etag(m: &Metadata) -> Option<String> {
    let modified = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!("{}-{}", m.len(), modified.as_nanos()))
}

fn failed(path: &Path, e: io::Error) -> StorageError {
    let shown = path.display();
    let (kind, message) = match e.kind() {
        io::ErrorKind::NotFound => (ErrorKind::NotFound, format!("{shown} doesn't exist any more")),
        io::ErrorKind::PermissionDenied if cfg!(target_os = "macos") => (
            ErrorKind::Other,
            format!(
                "macOS doesn't let this app read {shown}. You may be able to allow it in System Settings › Privacy & Security › Files and Folders."
            ),
        ),
        io::ErrorKind::PermissionDenied => (ErrorKind::Other, format!("You don't have permission to read {shown}")),
        _ => (ErrorKind::Other, format!("Couldn't read {shown}: {e}")),
    };
    StorageError::new(kind, message).with_source(e)
}

fn read_only<T>() -> Result<T> {
    Err(StorageError::other("files on this computer can't be changed from this app yet"))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| StorageError::other(e.to_string()))?
}

// ---------- listing ----------

/// Order of a folder's listing: folders first, then by name.
type Place = (bool, String, String);

fn place(is_file: bool, name: &str) -> Place {
    (is_file, name.to_lowercase(), name.to_owned())
}

/// One page of what is directly in `dir`, without hidden items. Links count
/// as what they lead to.
fn list(dir: &Path, prefix: &str, marker: Option<&str>, max: usize) -> Result<ListPage> {
    let after = marker.and_then(|m| Some(place(m.strip_prefix('f').is_some(), m.get(1..)?)));
    let mut found: Vec<(Place, Metadata)> = Vec::new();
    for e in std::fs::read_dir(dir).map_err(|e| failed(dir, e))? {
        let e = e.map_err(|e| failed(dir, e))?;
        // A name that isn't text can't be asked for later.
        let Ok(name) = e.file_name().into_string() else { continue };
        // Deleted meanwhile, or out of bounds: nothing to show.
        let Ok(mut meta) = e.metadata() else { continue };
        if name.starts_with('.') || flags(&meta).0 {
            continue;
        }
        if meta.is_symlink() {
            let Ok(target) = std::fs::metadata(e.path()) else { continue };
            meta = target;
        }
        // Reading a pipe or device could wait forever.
        if !meta.is_dir() && !meta.is_file() {
            continue;
        }
        let at = place(meta.is_file(), &name);
        if after.as_ref().is_none_or(|a| at > *a) {
            found.push((at, meta));
        }
    }
    found.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let more = found.len() > max;
    found.truncate(max);
    let last = found.last().map(|((is_file, _, name), _)| format!("{}{name}", if *is_file { 'f' } else { 'd' }));
    let mut page = ListPage { next_marker: last.filter(|_| more), ..ListPage::default() };
    for ((is_file, _, name), meta) in found {
        if is_file {
            page.blobs.push(entry(format!("{prefix}{name}"), &meta));
        } else {
            page.folders.push(format!("{prefix}{name}/"));
        }
    }
    Ok(page)
}

/// A walk through everything below a folder that can stop after any file and
/// go on there. Hidden files are included; links are not followed, and
/// folders that can't be read are left out.
struct Walk {
    out: Vec<BlobEntry>,
    max: usize,
    more: bool,
}

impl Walk {
    /// `after`: the path below `dir` of the last file already seen.
    fn folder(&mut self, dir: &Path, name: &str, after: Option<&str>) -> io::Result<()> {
        let mut entries = std::fs::read_dir(dir)?
            .filter_map(|e| {
                let e = e.ok()?;
                Some((e.file_name().into_string().ok()?, e))
            })
            .collect::<Vec<_>>();
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let (seen, below) = match after {
            Some(a) => a.split_once('/').map_or((Some(a), None), |(s, b)| (Some(s), Some(b))),
            None => (None, None),
        };
        for (leaf, e) in entries {
            let again = seen == Some(leaf.as_str());
            if seen.is_some_and(|s| leaf.as_str() < s) || (again && below.is_none()) {
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                if !elsewhere(&e.path()) {
                    let _ = self.folder(&e.path(), &format!("{name}{leaf}/"), below.filter(|_| again));
                }
            } else if kind.is_file() {
                let Ok(meta) = e.metadata() else { continue };
                if ignored(&leaf, meta.len()) {
                    continue;
                }
                if self.out.len() == self.max {
                    self.more = true;
                } else {
                    self.out.push(entry(format!("{name}{leaf}"), &meta));
                }
            }
            if self.more {
                return Ok(());
            }
        }
        Ok(())
    }
}

/// Other disks, or the same one a second time, inside the start-up disk.
fn elsewhere(dir: &Path) -> bool {
    cfg!(target_os = "macos") && (dir == Path::new("/Volumes") || dir == Path::new("/System/Volumes"))
}

#[async_trait]
impl Storage for LocalDisk {
    async fn list_roots(&self) -> Result<Vec<String>> {
        Ok(self.roots())
    }

    async fn create_root(&self, _: &str) -> Result<()> {
        read_only()
    }

    async fn delete_root(&self, _: &str) -> Result<()> {
        read_only()
    }

    async fn list_folder(&self, container: &str, prefix: &str, marker: Option<&str>, max: u32, _: bool) -> Result<ListPage> {
        let dir = self.path(container, prefix)?;
        let (prefix, marker) = (prefix.to_owned(), marker.map(str::to_owned));
        blocking(move || list(&dir, &prefix, marker.as_deref(), max as usize)).await
    }

    async fn list_flat_page(&self, container: &str, prefix: &str, _: bool, marker: Option<&str>, max: Option<u32>) -> Result<ListPage> {
        let dir = self.path(container, prefix)?;
        let prefix = prefix.to_owned();
        let after = marker.and_then(|m| m.strip_prefix(prefix.as_str())).map(str::to_owned);
        blocking(move || {
            let mut walk = Walk { out: Vec::new(), max: max.map_or(FLAT_PAGE, |m| m as usize), more: false };
            walk.folder(&dir, &prefix, after.as_deref()).map_err(|e| failed(&dir, e))?;
            let next_marker = walk.out.last().filter(|_| walk.more).map(|b| b.name.clone());
            Ok(ListPage { folders: Vec::new(), blobs: walk.out, next_marker })
        })
        .await
    }

    async fn exists(&self, container: &str, name: &str) -> Result<bool> {
        let path = self.path(container, name)?;
        blocking(move || match std::fs::symlink_metadata(&path) {
            Ok(_) => Ok(true),
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(false),
            Err(e) => Err(failed(&path, e)),
        })
        .await
    }

    async fn properties(&self, container: &str, name: &str) -> Result<BlobProperties> {
        let path = self.path(container, name)?;
        let name = name.to_owned();
        blocking(move || {
            let m = std::fs::metadata(&path).map_err(|e| failed(&path, e))?;
            Ok(BlobProperties {
                url: path.display().to_string(),
                size: Some(m.len()),
                content_type: content_type(&name),
                content_encoding: None,
                content_language: None,
                content_disposition: None,
                cache_control: None,
                content_md5: None,
                etag: None,
                created_ms: ms(m.created()),
                last_modified_ms: ms(m.modified()),
                blob_type: None,
                access_tier: tier(&m),
                access_tier_inferred: None,
                archive_status: None,
                lease_state: None,
                lease_status: None,
                server_encrypted: None,
                version_id: None,
                metadata: Default::default(),
                name,
            })
        })
        .await
    }

    async fn delete(&self, _: &str, _: &str) -> Result<()> {
        read_only()
    }

    async fn copy(&self, _: &str, _: &str, _: &str, _: &str) -> Result<()> {
        read_only()
    }

    fn features(&self) -> Features {
        Features { no_links_reason: Some("Files on this computer can't be shared with a link".into()), ..Features::default() }
    }

    fn local_path(&self, container: &str, name: &str) -> Result<Option<PathBuf>> {
        self.path(container, name).map(Some)
    }

    fn ignores_case(&self) -> bool {
        cfg!(any(target_os = "macos", windows))
    }

    async fn has_real_folders(&self, _: &str) -> Result<bool> {
        Ok(true)
    }

    async fn rename_path(&self, _: &str, _: &str, _: &str, _: bool) -> Result<()> {
        read_only()
    }

    async fn create_directory(&self, _: &str, _: &str) -> Result<()> {
        read_only()
    }

    async fn delete_directory(&self, _: &str, _: &str) -> Result<()> {
        read_only()
    }

    async fn create_empty_file(&self, _: &str, _: &str) -> Result<()> {
        read_only()
    }

    async fn upload(
        &self,
        _: &str,
        _: &str,
        _: &Path,
        _: &SessionSlot,
        _: ProgressFn,
        _: &CancelToken,
    ) -> std::result::Result<u64, TransferError> {
        Ok(read_only()?)
    }

    async fn download_from(&self, container: &str, name: &str, from: Option<&ContinueFrom>) -> Result<Download> {
        let path = self.path(container, name)?;
        let err = |e| failed(&path, e);
        if !tokio::fs::metadata(&path).await.map_err(err)?.is_file() {
            return Err(StorageError::other(format!("{} is not a file", path.display())));
        }
        let mut file = tokio::fs::File::open(&path).await.map_err(err)?;
        let meta = file.metadata().await.map_err(err)?;
        let (etag, size) = (etag(&meta), meta.len());
        let start = match from {
            Some(f) if etag.as_ref() != Some(&f.etag) => {
                return Err(StorageError::new(ErrorKind::Changed, format!("{} has changed", path.display())));
            }
            Some(f) => file.seek(SeekFrom::Start(f.offset)).await.map_err(err)?,
            None => 0,
        };
        let body = futures::stream::try_unfold((file, path), |(mut file, path)| async move {
            let mut buf = vec![0; READ_SIZE];
            let n = file.read(&mut buf).await.map_err(|e| failed(&path, e))?;
            buf.truncate(n);
            Ok((n > 0).then(|| (Bytes::from(buf), (file, path))))
        });
        Ok(Download { body: body.boxed(), start, size: Some(size), etag })
    }
}
