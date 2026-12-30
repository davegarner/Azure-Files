//! What one folder has that another lacks, in any two accounts. Goes by
//! names, sizes and dates; contents are not read.

use std::collections::HashMap;

use serde::Serialize;

use crate::{
    ops::{OpError, FOLDER_PLACEHOLDER},
    storage::{BlobEntry, CancelToken, Result, Storage},
};

/// A folder of a connected account. `prefix` is empty or ends in "/".
#[derive(Clone, Copy)]
pub struct Folder<'a> {
    pub storage: &'a dyn Storage,
    pub container: &'a str,
    pub prefix: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Not in the destination.
    Missing,
    /// In both, with different sizes. In a sync plan the source is also the
    /// one changed last (see [`Kind::Conflict`]).
    Size,
    /// In both with the same size, but the source was changed after the
    /// destination: it may have other contents.
    Newer,
    /// In both with different sizes, but the destination was changed last, or
    /// nobody can tell. Only in a sync plan: copying would undo that change.
    Conflict,
    /// Only in the destination.
    Extra,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    pub size: u64,
    pub last_modified_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Difference {
    pub kind: Kind,
    /// Name below the folder it was found in.
    pub path: String,
    /// Name below the destination folder a copy belongs under. Differs from
    /// `path` where the file is there in other upper and lower case.
    pub to: String,
    pub source: Option<FileInfo>,
    pub dest: Option<FileInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    /// By kind, then by name.
    pub differences: Vec<Difference>,
    /// Files that seem to be the same.
    pub same: usize,
}

/// Compare everything below two folders. `found` hears how many files were
/// listed so far; `None` when cancelled. `same_account`: both folders belong
/// to one account of the app.
pub async fn compare(
    source: Folder<'_>,
    dest: Folder<'_>,
    same_account: bool,
    found: &(dyn Fn(usize) + Sync),
    cancel: &CancelToken,
) -> std::result::Result<Option<Comparison>, OpError> {
    if same_account && source.container == dest.container {
        if source.prefix == dest.prefix {
            return Err("both panes show the same folder".into());
        }
        if source.prefix.starts_with(dest.prefix) || dest.prefix.starts_with(source.prefix) {
            return Err("one of these folders is inside the other".into());
        }
    }
    let count = std::sync::atomic::AtomicUsize::new(0);
    let count = |n: usize| found(count.fetch_add(n, std::sync::atomic::Ordering::Relaxed) + n);
    let (a, b) = futures::try_join!(files(source, &count, cancel), files(dest, &count, cancel))?;
    let (Some(a), Some(b)) = (a, b) else { return Ok(None) };
    let fold = source.storage.ignores_case() || dest.storage.ignores_case();
    Ok(Some(differences(a, b, fold, dest.storage.ignores_case())?))
}

/// Every file below the folder, with its name below it.
pub(crate) async fn files(f: Folder<'_>, count: &(dyn Fn(usize) + Sync), cancel: &CancelToken) -> Result<Option<Vec<BlobEntry>>> {
    let mut out: Vec<BlobEntry> = Vec::new();
    let mut marker: Option<String> = None;
    loop {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let page = f.storage.list_flat_page(f.container, f.prefix, false, marker.as_deref(), None).await?;
        let before = out.len();
        out.extend(page.blobs.into_iter().filter_map(|mut b| {
            let path = b.name.strip_prefix(f.prefix)?;
            // An empty placeholder only keeps a folder visible.
            let placeholder = b.size == 0 && path.rsplit('/').next() == Some(FOLDER_PLACEHOLDER);
            if b.is_directory || path.is_empty() || path.ends_with('/') || placeholder {
                return None;
            }
            b.name.drain(..f.prefix.len());
            Some(b)
        }));
        count(out.len() - before);
        match page.next_marker {
            Some(m) => marker = Some(m),
            None => return Ok(Some(out)),
        }
    }
}

/// `fold`: names differing only in upper and lower case are the same file.
pub(crate) fn differences(
    source: Vec<BlobEntry>,
    dest: Vec<BlobEntry>,
    fold: bool,
    dest_folds: bool,
) -> std::result::Result<Comparison, OpError> {
    let info = |b: &BlobEntry| FileInfo { size: b.size, last_modified_ms: b.last_modified_ms };
    let mut exact: HashMap<&str, usize> = HashMap::new();
    let mut folded: HashMap<String, usize> = HashMap::new();
    for (i, b) in dest.iter().enumerate() {
        exact.insert(&b.name, i);
        if fold {
            folded.entry(b.name.to_lowercase()).or_insert(i);
        }
    }
    let mut matched = vec![false; dest.len()];
    let mut landing: HashMap<String, &str> = HashMap::new();
    let mut out = Comparison { differences: Vec::new(), same: 0 };
    for a in &source {
        if dest_folds && let Some(other) = landing.insert(a.name.to_lowercase(), &a.name) {
            return Err(OpError::Invalid(format!(
                "{other} and {} differ only in upper and lower case, which the other folder treats as the same file",
                a.name
            )));
        }
        let other = exact.get(a.name.as_str()).copied().or_else(|| if fold { folded.get(&a.name.to_lowercase()).copied() } else { None });
        let kind = match other.map(|i| &dest[i]) {
            None => Kind::Missing,
            Some(b) if a.size != b.size => Kind::Size,
            // Copies are younger than what they were made from.
            Some(b) if a.last_modified_ms > b.last_modified_ms && b.last_modified_ms.is_some() => Kind::Newer,
            Some(_) => {
                out.same += 1;
                matched[other.expect("has a counterpart")] = true;
                continue;
            }
        };
        if let Some(i) = other {
            matched[i] = true;
        }
        out.differences.push(Difference {
            kind,
            path: a.name.clone(),
            to: other.map_or_else(|| a.name.clone(), |i| dest[i].name.clone()),
            source: Some(info(a)),
            dest: other.map(|i| info(&dest[i])),
        });
    }
    out.differences.extend(dest.iter().zip(matched).filter(|(_, m)| !m).map(|(b, _)| Difference {
        kind: Kind::Extra,
        path: b.name.clone(),
        to: b.name.clone(),
        source: None,
        dest: Some(info(b)),
    }));
    out.differences.sort_by(|a, b| (a.kind, &a.path).cmp(&(b.kind, &b.path)));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64, ms: i64) -> BlobEntry {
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

    fn kinds(c: &Comparison) -> Vec<(Kind, &str, &str)> {
        c.differences.iter().map(|d| (d.kind, d.path.as_str(), d.to.as_str())).collect()
    }

    #[test]
    fn tells_what_a_copy_would_change() {
        let source = vec![file("new", 1, 1), file("size", 2, 1), file("edited", 5, 20), file("copied", 5, 1), file("Case", 1, 1)];
        let dest = vec![file("size", 3, 9), file("edited", 5, 10), file("copied", 5, 9), file("extra", 1, 1), file("case", 1, 9)];
        let c = differences(source.clone(), dest.clone(), false, false).unwrap();
        assert_eq!(c.same, 1);
        assert_eq!(
            kinds(&c),
            [
                (Kind::Missing, "Case", "Case"),
                (Kind::Missing, "new", "new"),
                (Kind::Size, "size", "size"),
                (Kind::Newer, "edited", "edited"),
                (Kind::Extra, "case", "case"),
                (Kind::Extra, "extra", "extra"),
            ]
        );
        let c = differences(source, dest, true, false).unwrap();
        assert_eq!((c.same, c.differences.len()), (2, 4));
    }

    #[test]
    fn a_copy_goes_to_the_name_the_file_has_there() {
        let c = differences(vec![file("A.txt", 1, 1)], vec![file("a.TXT", 2, 1)], true, false).unwrap();
        assert_eq!(kinds(&c), [(Kind::Size, "A.txt", "a.TXT")]);
    }

    #[test]
    fn names_that_would_end_up_as_one_file_are_refused() {
        let both = || vec![file("a", 1, 1), file("A", 1, 1)];
        assert!(differences(both(), vec![], true, true).is_err());
        assert_eq!(differences(both(), vec![], true, false).unwrap().differences.len(), 2);
    }

    #[test]
    fn unknown_dates_are_not_a_difference() {
        let undated = BlobEntry { last_modified_ms: None, ..file("a", 1, 1) };
        assert_eq!(differences(vec![file("a", 1, 5)], vec![undated.clone()], false, false).unwrap().same, 1);
        assert_eq!(differences(vec![undated], vec![file("a", 1, 5)], false, false).unwrap().same, 1);
    }
}
