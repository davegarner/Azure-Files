//! Rename many files and folders at once, each within its own folder. Never
//! overwrites: a new name that is taken stops everything before it starts.
//! Items may take each other's names (1 -> 2, 2 -> 3, or a swap).

use std::collections::HashSet;

use serde::Deserialize;

use crate::{
    listing::{existing_names, list_flat},
    ops::{leaf, move_blob, parent, run_each, validate_segment, BulkFailure, BulkResult, OpError},
    storage::{self, Storage, StorageError},
};

/// A file, or a folder ending in "/", and the name it is to have.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewName {
    pub from: String,
    pub name: String,
}

struct Step {
    /// The name to report it by.
    was: String,
    /// Where it is now.
    from: String,
    to: String,
}

/// How names are compared: which two can't exist side by side.
#[derive(Clone, Copy)]
struct Same {
    case: bool,
    /// A file and a folder can't share a name.
    folders: bool,
}

impl Same {
    fn key(self, name: &str) -> String {
        let name = if self.folders { name.trim_end_matches('/') } else { name };
        if self.case { name.to_lowercase() } else { name.to_string() }
    }
}

pub async fn rename_many(s: &dyn Storage, container: &str, wanted: Vec<NewName>) -> Result<BulkResult, OpError> {
    let mut steps = Vec::new();
    for w in wanted {
        validate_segment(&w.name).map_err(|e| format!("“{}”: {e}", w.name))?;
        let slash = if w.from.ends_with('/') { "/" } else { "" };
        let to = format!("{}{}{slash}", parent(&w.from), w.name.trim());
        if to != w.from {
            steps.push(Step { was: w.from.clone(), from: w.from, to });
        }
    }
    if steps.is_empty() {
        return Err("none of the names would change".into());
    }
    let real_folders = s.has_real_folders(container).await?;
    let same = Same { case: s.ignores_case(), folders: real_folders };
    let mut targets = HashSet::new();
    if let Some(twice) = steps.iter().find(|x| !targets.insert(same.key(&x.to))) {
        return Err(format!("more than one item would be called {}", leaf(&twice.to)).into());
    }
    let taken = taken(s, container, &steps, same).await?;
    if !taken.is_empty() {
        let more = if taken.len() > 5 { format!(" and {} more", taken.len() - 5) } else { String::new() };
        let names: Vec<&str> = taken.iter().take(5).map(|n| leaf(n)).collect();
        return Err(format!("already in use: {}{more}. Nothing was renamed", names.join(", ")).into());
    }
    Ok(run(s, container, steps, same, real_folders).await)
}

/// New names held by something that isn't itself getting another name.
async fn taken(s: &dyn Storage, container: &str, steps: &[Step], same: Same) -> storage::Result<Vec<String>> {
    let leaving: HashSet<String> = steps.iter().map(|x| same.key(&x.from)).collect();
    let (folders, files): (Vec<String>, Vec<String>) = steps
        .iter()
        .filter(|x| !leaving.contains(&same.key(&x.to)))
        .map(|x| x.to.clone())
        .partition(|to| to.ends_with('/') && !same.folders);
    let names: Vec<String> = files.iter().map(|n| n.trim_end_matches('/').to_string()).collect();
    let mut found: Vec<String> = if same.case {
        // A listing would miss names in other upper and lower case.
        let mut found = Vec::new();
        for n in names {
            if s.exists(container, &n).await? {
                found.push(n);
            }
        }
        found
    } else {
        existing_names(s, container, &names).await?.into_iter().collect()
    };
    // A folder that is only a prefix exists while something is in it.
    for f in folders {
        let page = s.list_flat_page(container, &f, false, None, Some(1)).await?;
        if !page.blobs.is_empty() {
            found.push(f);
        }
    }
    found.sort();
    Ok(found)
}

/// Rename each item once its new name is free. One that fails keeps its old
/// name, so whatever was to have that name is left alone too.
async fn run(s: &dyn Storage, container: &str, mut waiting: Vec<Step>, same: Same, real_folders: bool) -> BulkResult {
    let mut out = BulkResult::default();
    let mut stuck: HashSet<String> = HashSet::new();
    while !waiting.is_empty() {
        let (blocked, rest): (Vec<Step>, Vec<Step>) = waiting.into_iter().partition(|x| stuck.contains(&same.key(&x.to)));
        waiting = rest;
        if !blocked.is_empty() {
            for x in blocked {
                stuck.insert(same.key(&x.from));
                out.failed.push(failure(&x, &StorageError::other(format!("{} is still in use", leaf(&x.to)))));
            }
            continue;
        }
        let held: HashSet<String> = waiting.iter().map(|x| same.key(&x.from)).collect();
        // Only in other upper and lower case: it holds its own new name.
        let free = |x: &Step| !held.contains(&same.key(&x.to)) || same.key(&x.to) == same.key(&x.from);
        let (ready, rest): (Vec<Step>, Vec<Step>) = waiting.into_iter().partition(free);
        waiting = rest;
        if ready.is_empty() {
            // They wait for each other in a circle: move one out of the way.
            let mut x = waiting.remove(0);
            let slash = if x.from.ends_with('/') { "/" } else { "" };
            let aside = format!("{}{}.renaming-{}{slash}", parent(&x.from), leaf(&x.from), crate::accounts::new_account_id());
            match rename(s, container, &x.from, &aside, real_folders).await {
                Ok(()) => {
                    x.from = aside;
                    waiting.push(x);
                }
                Err(e) => {
                    stuck.insert(same.key(&x.from));
                    out.failed.push(failure(&x, &e));
                }
            }
            continue;
        }
        // A folder may be many files: one folder at a time.
        let (folders, files): (Vec<Step>, Vec<Step>) = ready.into_iter().partition(|x| x.from.ends_with('/'));
        let mut done: Vec<(Step, storage::Result<()>)> = run_each(files, |x| async move {
            let r = rename(s, container, &x.from, &x.to, real_folders).await;
            (x, r)
        })
        .await;
        for x in folders {
            let r = rename(s, container, &x.from, &x.to, real_folders).await;
            done.push((x, r));
        }
        for (x, r) in done {
            match r {
                Ok(()) => out.succeeded += 1,
                Err(e) => {
                    stuck.insert(same.key(&x.from));
                    out.failed.push(failure(&x, &e));
                }
            }
        }
    }
    out.sort_failures();
    out
}

fn failure(x: &Step, e: &StorageError) -> BulkFailure {
    let now = if x.from == x.was { String::new() } else { format!(" (it is now called {})", leaf(&x.from)) };
    BulkFailure::new(x.was.clone(), format!("{e}{now}"), e)
}

async fn rename(s: &dyn Storage, container: &str, from: &str, to: &str, real_folders: bool) -> storage::Result<()> {
    if real_folders {
        return s.rename_path(container, from, to, false).await;
    }
    if !from.ends_with('/') {
        return move_blob(s, container, from, container, to).await;
    }
    let files = list_flat(s, container, from, false).await?;
    let total = files.len();
    let moved = run_each(files, |f| async move {
        let r = move_blob(s, container, &f.name, container, &format!("{to}{}", &f.name[from.len()..])).await;
        (f.name, r)
    })
    .await;
    let mut failed = moved.into_iter().filter_map(|(name, r)| r.err().map(|e| (name, e)));
    match failed.next() {
        None => Ok(()),
        Some((name, e)) => {
            let n = failed.count() + 1;
            let text = format!("{n} of its {total} files could not be moved to {}; {name}: {e}", leaf(to));
            Err(StorageError::new(e.kind(), text).with_source(e))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, path::Path, sync::Mutex};

    use super::*;
    use crate::storage::{
        BlobEntry, BlobProperties, CancelToken, ContinueFrom, Download, ListPage, ProgressFn, Result, SessionSlot, TransferError,
    };

    /// Files by name; each holds the name it started with.
    #[derive(Default)]
    struct Fake {
        files: Mutex<BTreeMap<String, String>>,
        real_folders: bool,
        ignores_case: bool,
        /// Can't be moved.
        locked: Option<&'static str>,
    }

    impl Fake {
        fn new(names: &[&str]) -> Self {
            Self { files: Mutex::new(names.iter().map(|n| (n.to_string(), n.to_string())).collect()), ..Self::default() }
        }

        fn now(&self) -> Vec<String> {
            self.files.lock().unwrap().iter().map(|(name, was)| format!("{was}>{name}")).collect()
        }

        fn key(&self, name: &str) -> Option<String> {
            let files = self.files.lock().unwrap();
            files.keys().find(|k| if self.ignores_case { k.eq_ignore_ascii_case(name) } else { *k == name }).cloned()
        }
    }

    #[async_trait::async_trait]
    impl Storage for Fake {
        async fn list_roots(&self) -> Result<Vec<String>> { unimplemented!() }
        async fn create_root(&self, _: &str) -> Result<()> { unimplemented!() }
        async fn delete_root(&self, _: &str) -> Result<()> { unimplemented!() }
        async fn list_folder(&self, _: &str, _: &str, _: Option<&str>, _: u32, _: bool) -> Result<ListPage> { unimplemented!() }
        async fn list_flat_page(&self, _: &str, prefix: &str, _: bool, _: Option<&str>, _: Option<u32>) -> Result<ListPage> {
            let entry = |n: &String| BlobEntry {
                name: n.clone(), size: 1, last_modified_ms: None, content_type: None, access_tier: None,
                deleted: false, remaining_retention_days: None, is_directory: false,
            };
            let blobs = self.files.lock().unwrap().keys().filter(|n| n.starts_with(prefix)).map(entry).collect();
            Ok(ListPage { blobs, ..Default::default() })
        }
        async fn exists(&self, _: &str, name: &str) -> Result<bool> { Ok(self.key(name).is_some()) }
        async fn properties(&self, _: &str, _: &str) -> Result<BlobProperties> { unimplemented!() }
        async fn delete(&self, _: &str, name: &str) -> Result<()> {
            self.files.lock().unwrap().remove(name).map(|_| ()).ok_or_else(|| StorageError::other("gone"))
        }
        async fn copy(&self, _: &str, from: &str, _: &str, to: &str) -> Result<()> {
            if self.locked == Some(from) {
                return Err(StorageError::other("locked"));
            }
            let mut files = self.files.lock().unwrap();
            let was = files.get(from).cloned().ok_or_else(|| StorageError::other("gone"))?;
            assert!(files.insert(to.to_string(), was).is_none(), "{to} was overwritten");
            Ok(())
        }
        fn ignores_case(&self) -> bool { self.ignores_case }
        async fn has_real_folders(&self, _: &str) -> Result<bool> { Ok(self.real_folders) }
        async fn rename_path(&self, _: &str, from: &str, to: &str, overwrite: bool) -> Result<()> {
            assert!(!overwrite);
            if self.key(to).is_some_and(|k| k != from) {
                return Err(StorageError::other("exists"));
            }
            let mut files = self.files.lock().unwrap();
            let was = files.remove(from).ok_or_else(|| StorageError::other("gone"))?;
            files.insert(to.to_string(), was);
            Ok(())
        }
        async fn create_empty_file(&self, _: &str, _: &str) -> Result<()> { unimplemented!() }
        async fn upload(&self, _: &str, _: &str, _: &Path, _: &SessionSlot, _: ProgressFn, _: &CancelToken) -> std::result::Result<u64, TransferError> {
            unimplemented!()
        }
        async fn download_from(&self, _: &str, _: &str, _: Option<&ContinueFrom>) -> Result<Download> { unimplemented!() }
    }

    fn names(pairs: &[(&str, &str)]) -> Vec<NewName> {
        pairs.iter().map(|(from, name)| NewName { from: from.to_string(), name: name.to_string() }).collect()
    }

    #[tokio::test]
    async fn items_can_take_each_others_names() {
        for real_folders in [false, true] {
            let s = Fake { real_folders, ..Fake::new(&["d/1", "d/2", "d/3", "d/a", "d/b", "d/c"]) };
            let wanted = names(&[("d/1", "2"), ("d/2", "3"), ("d/3", "4"), ("d/a", "b"), ("d/b", "c"), ("d/c", "a")]);
            let r = rename_many(&s, "c", wanted).await.unwrap();
            assert_eq!((r.succeeded, r.failed.len()), (6, 0));
            assert_eq!(s.now(), ["d/1>d/2", "d/2>d/3", "d/3>d/4", "d/c>d/a", "d/a>d/b", "d/b>d/c"]);
        }
    }

    #[tokio::test]
    async fn folders_move_with_their_files() {
        let s = Fake::new(&["x/1", "x/s/2", "y/3", "x"]);
        let r = rename_many(&s, "c", names(&[("x/", "y"), ("y/", "z")])).await.unwrap();
        assert_eq!((r.succeeded, r.failed.len()), (2, 0));
        assert_eq!(s.now(), ["x>x", "x/1>y/1", "x/s/2>y/s/2", "y/3>z/3"]);
    }

    #[tokio::test]
    async fn a_failure_never_overwrites_what_stayed() {
        let s = Fake { locked: Some("3"), ..Fake::new(&["1", "2", "3", "9"]) };
        let r = rename_many(&s, "c", names(&[("1", "2"), ("2", "3"), ("3", "4"), ("9", "8")])).await.unwrap();
        assert_eq!(r.succeeded, 1);
        assert_eq!(r.failed.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
        assert_eq!(s.now(), ["1>1", "2>2", "3>3", "9>8"]);
    }

    #[tokio::test]
    async fn taken_names_stop_everything() {
        let s = Fake::new(&["1", "2", "other", "f/1", "g/1"]);
        for (wanted, text) in [
            (vec![("1", "new"), ("2", "other")], "other"),
            (vec![("1", "same"), ("2", "same")], "more than one"),
            (vec![("f/", "g")], "g"),
            (vec![("1", "a/b")], "cannot contain"),
            (vec![("1", "1")], "none of the names"),
        ] {
            let e = rename_many(&s, "c", names(&wanted)).await.unwrap_err().to_string();
            assert!(e.contains(text), "{e}");
        }
        assert_eq!(s.now(), ["1>1", "2>2", "f/1>f/1", "g/1>g/1", "other>other"]);
    }

    #[tokio::test]
    async fn upper_and_lower_case() {
        let s = Fake { ignores_case: true, real_folders: true, ..Fake::new(&["a", "b", "Other"]) };
        assert_eq!(rename_many(&s, "c", names(&[("a", "A")])).await.unwrap().succeeded, 1);
        assert!(rename_many(&s, "c", names(&[("b", "OTHER")])).await.is_err());
        assert!(rename_many(&s, "c", names(&[("A", "x"), ("b", "X")])).await.is_err());
        assert_eq!(s.now(), ["a>A", "Other>Other", "b>b"]);
    }
}
