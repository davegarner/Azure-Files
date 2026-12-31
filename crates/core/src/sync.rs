//! One-way sync between a folder on this computer and one in an account: what
//! to transfer so that the destination has everything the source has. Only
//! plans; nothing is ever deleted, and files only the destination has are
//! left alone. Goes by names, sizes and dates, like [`crate::compare`].

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::UNIX_EPOCH,
};

use serde::{Deserialize, Serialize};

use crate::{
    compare::{differences, files, Difference, FileInfo, Folder, Kind},
    ops::{OpError, FOLDER_PLACEHOLDER},
    storage::{BlobEntry, CancelToken},
    transfers::{
        is_partial,
        plan::{local_path_for, TransferItem},
    },
};

/// Names that differ only in upper and lower case are one file on this
/// computer. (True of nearly every Mac and Windows disk; on the others two
/// such files are reported instead of synced.)
const LOCAL_IGNORES_CASE: bool = cfg!(any(target_os = "macos", windows));

/// Files the system leaves in folders; nobody wants copies of them.
const JUNK: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// From this computer to the account.
    Up,
    /// From the account to this computer.
    Down,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Step {
    #[serde(flatten)]
    pub difference: Difference,
    /// The transfer that would settle it; `None` for [`Kind::Extra`].
    pub item: Option<TransferItem>,
}

/// A file that can't be part of the sync.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// By kind, then by name.
    pub steps: Vec<Step>,
    /// Files that seem to be the same.
    pub same: usize,
    pub skipped: Vec<Skipped>,
}

/// Compare everything below `local` and `remote`. `found` hears how many
/// files were listed so far; `None` when cancelled.
pub async fn plan(
    local: PathBuf,
    remote: Folder<'_>,
    direction: Direction,
    found: &(dyn Fn(usize) + Sync),
    cancel: &CancelToken,
) -> Result<Option<Plan>, OpError> {
    // Also when downloading: a missing folder may be a disk that isn't connected.
    if !local.is_absolute() || !local.is_dir() {
        return Err(OpError::Invalid(format!("the folder {} can't be found on this computer", local.display())));
    }
    let count = AtomicUsize::new(0);
    let count = |n: usize| found(count.fetch_add(n, Ordering::Relaxed) + n);
    let here = async {
        let (dir, cancel) = (local.clone(), cancel.clone());
        let r = tokio::task::spawn_blocking(move || LocalFiles::below(&dir, &cancel)).await.map_err(|e| OpError::Invalid(e.to_string()))?;
        if let Ok(Some(l)) = &r {
            count(l.files.len());
        }
        r
    };
    let there = async { files(remote, &count, cancel).await.map_err(OpError::from) };
    let (Some(here), Some(there)) = futures::try_join!(here, there)? else { return Ok(None) };
    let (prefix, remote_folds) = (remote.prefix.to_string(), remote.storage.ignores_case());
    // Downloads look at the disk again; both can be long.
    tokio::task::spawn_blocking(move || match direction {
        Direction::Up => upload(&local, here, there, &prefix, remote_folds),
        Direction::Down => download(&local, here, there, &prefix, remote_folds),
    })
    .await
    .map_err(|e| OpError::Invalid(e.to_string()))?
    .map(Some)
}

/// What is in a local folder.
#[derive(Default)]
struct LocalFiles {
    /// Named by their path below the folder, with "/" on every system.
    files: Vec<BlobEntry>,
    /// Links to files or folders elsewhere. Never followed.
    links: Vec<String>,
    /// Folders that could not be read, and why.
    unreadable: Vec<Skipped>,
    /// Anything else a transfer can't read.
    odd: Vec<Skipped>,
}

impl LocalFiles {
    fn below(dir: &Path, cancel: &CancelToken) -> Result<Option<Self>, OpError> {
        let mut out = Self::default();
        let mut folders = vec![(dir.to_path_buf(), String::new())];
        while let Some((folder, rel)) = folders.pop() {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            if let Err(e) = out.add(&folder, &rel, &mut folders) {
                if rel.is_empty() {
                    return Err(OpError::Invalid(format!("can't read {}: {e}", folder.display())));
                }
                out.unreadable.push(skipped(rel, format!("this folder can't be read: {e}")));
            }
        }
        out.files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Some(out))
    }

    /// Add what is directly in `folder`, called `rel` below the top.
    fn add(&mut self, folder: &Path, rel: &str, folders: &mut Vec<(PathBuf, String)>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                self.odd.push(skipped(format!("{rel}{}", entry.file_name().to_string_lossy()), "its name is not valid text"));
                continue;
            };
            let path = format!("{rel}{name}");
            if kind.is_symlink() {
                self.links.push(path);
            } else if kind.is_dir() {
                folders.push((entry.path(), format!("{path}/")));
            } else if !kind.is_file() {
                self.odd.push(skipped(path, "not an ordinary file"));
            } else {
                match entry.metadata() {
                    Ok(m) if !ignored(&name, m.len()) => self.files.push(local_entry(path, &m)),
                    Ok(_) => {}
                    // Deleted since the folder was read.
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }
}

fn skipped(path: impl Into<String>, reason: impl Into<String>) -> Skipped {
    Skipped { path: path.into(), reason: reason.into() }
}

/// Not worth syncing, or (an unfinished download) harmful to sync.
pub(crate) fn ignored(name: &str, size: u64) -> bool {
    JUNK.contains(&name) || is_partial(name) || (size == 0 && name == FOLDER_PLACEHOLDER)
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn modified_ms(m: &std::fs::Metadata) -> Option<i64> {
    i64::try_from(m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

fn local_entry(name: String, m: &std::fs::Metadata) -> BlobEntry {
    BlobEntry {
        name,
        size: m.len(),
        last_modified_ms: modified_ms(m),
        content_type: None,
        access_tier: None,
        deleted: false,
        remaining_retention_days: None,
        is_directory: false,
    }
}

/// `path` below `dir`, in the system's own notation.
fn local_path(dir: &Path, path: &str) -> PathBuf {
    let mut out = dir.to_path_buf();
    out.extend(path.split('/'));
    out
}

fn item(blob_name: String, local: &Path, d: &Difference) -> TransferItem {
    TransferItem {
        blob_name,
        local_path: local.to_string_lossy().into_owned(),
        size: d.source.as_ref().map_or(0, |f| f.size),
        exists: d.dest.is_some(),
    }
}

/// A different size says that the files differ, not which one to keep: only
/// go ahead where the source is known to have changed last.
fn mark_conflict(d: &mut Difference) {
    let date = |f: &Option<FileInfo>| f.as_ref().and_then(|f| f.last_modified_ms);
    if d.kind == Kind::Size && !matches!((date(&d.source), date(&d.dest)), (Some(a), Some(b)) if a > b) {
        d.kind = Kind::Conflict;
    }
}

fn finish(mut steps: Vec<Step>, same: usize, mut skipped: Vec<Skipped>) -> Plan {
    steps.sort_by(|a, b| (a.difference.kind, &a.difference.path).cmp(&(b.difference.kind, &b.difference.path)));
    skipped.sort_by(|a, b| a.path.cmp(&b.path));
    Plan { steps, same, skipped }
}

/// Keep the first of names that would become one file at a destination that
/// ignores case.
fn one_of_each(files: &mut Vec<BlobEntry>, folds: bool, skip: &mut Vec<Skipped>) {
    let mut taken = HashSet::new();
    files.retain(|f| {
        let free = taken.insert(if folds { f.name.to_lowercase() } else { f.name.clone() });
        if !free {
            skip.push(skipped(&f.name, "another file would get the same name there"));
        }
        free
    });
}

fn upload(dir: &Path, here: LocalFiles, mut there: Vec<BlobEntry>, prefix: &str, remote_folds: bool) -> Result<Plan, OpError> {
    let LocalFiles { mut files, links, unreadable, odd } = here;
    let mut skip = [unreadable, odd].concat();
    skip.extend(links.into_iter().map(|l| skipped(l, "a link to somewhere else")));
    one_of_each(&mut files, remote_folds, &mut skip);
    there.retain(|b| !ignored(base_name(&b.name), b.size));
    let found = differences(files, there, remote_folds || LOCAL_IGNORES_CASE, false)?;
    let steps = found.differences.into_iter().map(|mut difference| {
        mark_conflict(&mut difference);
        let d = &difference;
        let item = d.source.is_some().then(|| item(format!("{prefix}{}", d.to), &local_path(dir, &d.path), d));
        Step { difference, item }
    });
    Ok(finish(steps.collect(), found.same, skip))
}

fn download(dir: &Path, here: LocalFiles, there: Vec<BlobEntry>, prefix: &str, remote_folds: bool) -> Result<Plan, OpError> {
    // Files in there would look missing here, and be replaced unasked.
    if let Some(u) = here.unreadable.first() {
        return Err(OpError::Invalid(format!("{}: {}", u.path, u.reason)));
    }
    let fold = |s: &str| if LOCAL_IGNORES_CASE { s.to_lowercase() } else { s.to_string() };
    let links: HashSet<String> = here.links.iter().map(|l| fold(l)).collect();
    // A download into a linked folder would end up outside this one.
    let behind_link = |path: &str| {
        let path = fold(path);
        links.contains(&path) || path.match_indices('/').any(|(i, _)| links.contains(&path[..i]))
    };
    let mut skip = Vec::new();
    let mut names: HashMap<String, String> = HashMap::new();
    let mut files = Vec::with_capacity(there.len());
    for mut b in there {
        if ignored(base_name(&b.name), b.size) {
            continue;
        }
        // Some characters and names don't work on every computer.
        let path = local_path_for(Path::new(""), &b.name, "").ok().map(|p| {
            let parts: Vec<_> = p.iter().map(|c| c.to_string_lossy().into_owned()).collect();
            parts.join("/")
        });
        match path {
            None => skip.push(skipped(b.name, "its name can't be used on this computer")),
            Some(p) if behind_link(&p) => skip.push(skipped(b.name, "there is a link to somewhere else in its place")),
            Some(p) if names.contains_key(&fold(&p)) => skip.push(skipped(b.name, "another file would get the same name here")),
            Some(p) => {
                names.insert(fold(&p), std::mem::replace(&mut b.name, p));
                files.push(b);
            }
        }
    }
    let found = differences(files, here.files, remote_folds || LOCAL_IGNORES_CASE, false)?;
    let mut steps = Vec::with_capacity(found.differences.len());
    for mut d in found.differences {
        if d.source.is_none() {
            steps.push(Step { difference: d, item: None });
            continue;
        }
        let name = names.remove(&fold(&d.path)).expect("every source file has a name");
        let local = local_path(dir, &d.to);
        // The disk has the last word: it may take two spellings (of an accent,
        // say) for one name, or hold a folder there.
        if d.kind == Kind::Missing && let Ok(m) = std::fs::symlink_metadata(&local) {
            if !m.is_file() {
                skip.push(skipped(name, "there is a folder with this name here"));
                continue;
            }
            d.kind = Kind::Conflict;
            d.dest = Some(FileInfo { size: m.len(), last_modified_ms: modified_ms(&m) });
        }
        mark_conflict(&mut d);
        let item = item(format!("{prefix}{name}"), &local, &d);
        d.path = name;
        steps.push(Step { difference: d, item: Some(item) });
    }
    Ok(finish(steps, found.same, skip))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            let d = std::env::temp_dir().join(format!("abc-sync-{}", crate::accounts::new_account_id()));
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }

        /// A file of `size` bytes last changed at `ms`.
        fn file(&self, path: &str, size: usize, ms: u64) -> &Self {
            let p = local_path(&self.0, path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, vec![b'x'; size]).unwrap();
            let at = UNIX_EPOCH + std::time::Duration::from_millis(ms);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(at).unwrap();
            self
        }

        fn read(&self) -> LocalFiles {
            LocalFiles::below(&self.0, &CancelToken::new()).unwrap().unwrap()
        }

        fn up(&self, there: Vec<BlobEntry>) -> Plan {
            upload(&self.0, self.read(), there, "p/", false).unwrap()
        }

        fn down(&self, there: Vec<BlobEntry>) -> Plan {
            download(&self.0, self.read(), there, "p/", false).unwrap()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn blob(name: &str, size: u64, ms: i64) -> BlobEntry {
        BlobEntry {
            name: name.into(),
            size,
            last_modified_ms: Some(ms),
            content_type: None,
            access_tier: None,
            deleted: false,
            remaining_retention_days: None,
            is_directory: false,
        }
    }

    fn kinds(p: &Plan) -> Vec<(Kind, &str)> {
        p.steps.iter().map(|s| (s.difference.kind, s.difference.path.as_str())).collect()
    }

    fn skips(p: &Plan) -> Vec<&str> {
        p.skipped.iter().map(|s| s.path.as_str()).collect()
    }

    #[test]
    fn uploads_what_is_new_or_changed_here() {
        let d = Dir::new();
        d.file("sub/new.txt", 3, 1000).file("grown", 5, 9000).file("edited", 4, 9000).file("same", 4, 1000).file("theirs", 4, 1000);
        let p = d.up(vec![blob("grown", 4, 5000), blob("edited", 4, 5000), blob("same", 4, 5000), blob("theirs", 9, 5000), blob("extra", 1, 1)]);
        assert_eq!(
            kinds(&p),
            [
                (Kind::Missing, "sub/new.txt"),
                (Kind::Size, "grown"),
                (Kind::Newer, "edited"),
                (Kind::Conflict, "theirs"),
                (Kind::Extra, "extra"),
            ]
        );
        assert_eq!((p.same, p.skipped.len()), (1, 0));
        let new = p.steps[0].item.as_ref().unwrap();
        assert_eq!((new.blob_name.as_str(), new.size, new.exists), ("p/sub/new.txt", 3, false));
        assert_eq!(Path::new(&new.local_path), d.0.join("sub").join("new.txt"));
        assert!(p.steps[1].item.as_ref().unwrap().exists);
        assert_eq!(p.steps[4].item, None, "nothing is done about files only the destination has");
    }

    #[test]
    fn downloads_what_is_new_or_changed_there() {
        let d = Dir::new();
        d.file("mine", 9, 9000).file("old", 1, 1000).file("only here", 1, 1).file("same", 2, 9000);
        let p = d.down(vec![blob("a/new", 3, 1), blob("mine", 4, 5000), blob("old", 2, 5000), blob("same", 2, 5000)]);
        assert_eq!(kinds(&p), [(Kind::Missing, "a/new"), (Kind::Size, "old"), (Kind::Conflict, "mine"), (Kind::Extra, "only here")]);
        assert_eq!(p.same, 1);
        let new = p.steps[0].item.as_ref().unwrap();
        assert_eq!((new.blob_name.as_str(), Path::new(&new.local_path)), ("p/a/new", d.0.join("a").join("new").as_path()));
    }

    #[test]
    fn an_unknown_date_is_no_reason_to_replace_a_file() {
        let d = Dir::new();
        d.file("a", 1, 9000);
        let undated = BlobEntry { last_modified_ms: None, ..blob("a", 2, 0) };
        assert_eq!(kinds(&d.up(vec![undated.clone()])), [(Kind::Conflict, "a")]);
        assert_eq!(kinds(&d.down(vec![undated])), [(Kind::Conflict, "a")]);
    }

    #[test]
    fn leaves_out_system_files_and_unfinished_downloads() {
        let d = Dir::new();
        d.file(".DS_Store", 1, 1).file("s/.keep", 0, 1).file("s/film.mp4.0a1b2c.part", 7, 1).file("my.part", 7, 1).file("k/.keep", 2, 1);
        assert_eq!(kinds(&d.up(vec![blob("x/.DS_Store", 1, 1)])), [(Kind::Missing, "k/.keep"), (Kind::Missing, "my.part")]);
    }

    #[test]
    fn names_that_do_not_work_here_are_changed_or_told() {
        let d = Dir::new();
        d.file("what_.txt", 1, 9000);
        let p = d.down(vec![blob("what?.txt", 1, 1), blob("new?", 1, 1), blob("new*", 1, 1), blob("../../up", 1, 1)]);
        assert_eq!((kinds(&p), p.same), (vec![(Kind::Missing, "new?")], 1));
        let new = p.steps[0].item.as_ref().unwrap();
        assert_eq!((new.blob_name.as_str(), Path::new(&new.local_path)), ("p/new?", d.0.join("new_").as_path()));
        assert_eq!(skips(&p), ["../../up", "new*"]);
    }

    #[test]
    fn files_that_would_become_one_are_not_both_sent() {
        let d = Dir::new();
        let p = d.down(vec![blob("A", 1, 1), blob("a", 1, 1)]);
        assert_eq!(p.steps.len(), if LOCAL_IGNORES_CASE { 1 } else { 2 });
        let mut files = vec![blob("B", 1, 1), blob("b", 1, 1)];
        let mut skip = Vec::new();
        one_of_each(&mut files, true, &mut skip);
        assert_eq!((files.len(), skip.len()), (1, 1));
    }

    #[test]
    fn a_folder_in_the_way_is_told() {
        let d = Dir::new();
        d.file("name/inside", 1, 1);
        let p = d.down(vec![blob("name", 1, 1)]);
        assert_eq!((kinds(&p), skips(&p)), (vec![(Kind::Extra, "name/inside")], vec!["name"]));
    }

    /// The same accent as one character or as two is one name on a Mac disk.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_the_disk_takes_for_the_same_is_not_replaced_unasked() {
        let d = Dir::new();
        d.file("caf\u{e9}", 3, 9000);
        let p = d.down(vec![blob("cafe\u{301}", 5, 1000)]);
        assert_eq!(p.steps[0].difference.kind, Kind::Conflict);
        assert!(p.steps[0].item.as_ref().unwrap().exists);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let (d, outside) = (Dir::new(), Dir::new());
        outside.file("secret", 1, 1);
        std::os::unix::fs::symlink(&outside.0, d.0.join("link")).unwrap();
        std::os::unix::fs::symlink(outside.0.join("secret"), d.0.join("file")).unwrap();
        let p = d.up(vec![]);
        assert_eq!((p.steps.len(), skips(&p)), (0, vec!["file", "link"]));
        let p = d.down(vec![blob("link/x/y", 1, 1), blob("file", 1, 1), blob("linked", 1, 1)]);
        assert_eq!((kinds(&p), skips(&p)), (vec![(Kind::Missing, "linked")], vec!["file", "link/x/y"]));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_read_stops_a_download_only() {
        use std::os::unix::fs::PermissionsExt;
        let d = Dir::new();
        d.file("a", 1, 1).file("shut/b", 1, 1);
        let shut = d.0.join("shut");
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::read_dir(&shut).is_ok(); // root reads everything
        let (up, down) = (d.up(vec![]), download(&d.0, d.read(), vec![blob("shut/b", 1, 1)], "", false));
        std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
        if !readable {
            assert_eq!((kinds(&up), skips(&up)), (vec![(Kind::Missing, "a")], vec!["shut/"]));
            assert!(down.is_err());
        }
    }
}
