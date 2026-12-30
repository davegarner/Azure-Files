//! What takes up the space in a folder: by subfolder, file type and access
//! tier, and the largest files.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
};

use serde::Serialize;

use crate::{
    listing::is_file,
    storage::{BlobEntry, CancelToken, Result, Storage},
};

/// Groups listed by name; the smaller ones are added up in `Groups::rest`.
const MAX_GROUPS: usize = 200;
const MAX_LARGEST: usize = 50;
/// Longer "extensions" are part of a name, as in "Letter to Mr. Montgomery".
const MAX_EXTENSION: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Total {
    pub files: u64,
    pub bytes: u64,
}

impl Total {
    fn add(&mut self, other: Total) {
        self.files += other.files;
        self.bytes = self.bytes.saturating_add(other.bytes);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    /// Empty for files that have none: not in a subfolder, no extension, no tier.
    pub name: String,
    #[serde(flatten)]
    pub total: Total,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Groups {
    /// Largest first.
    pub list: Vec<Group>,
    /// How many more there are, and their total.
    pub more: usize,
    pub rest: Total,
}

/// Ordered by size, then name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LargeFile {
    pub size: u64,
    /// Full name.
    pub name: String,
    pub last_modified_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub total: Total,
    /// By folder directly below the one asked about.
    pub folders: Groups,
    /// By extension, in lower case and without the dot.
    pub types: Groups,
    pub tiers: Groups,
    /// Largest first.
    pub largest: Vec<LargeFile>,
    /// False when it was stopped: this is what was counted until then.
    pub complete: bool,
}

/// Add up everything below `prefix` (empty or ending in "/"), however much
/// that is; `found` hears the total so far. Holds totals, not the listing.
pub async fn usage(
    s: &dyn Storage,
    container: &str,
    prefix: &str,
    found: &(dyn Fn(Total) + Sync),
    cancel: &CancelToken,
) -> Result<Usage> {
    let mut count = Count::default();
    let mut marker: Option<String> = None;
    loop {
        if cancel.is_cancelled() {
            return Ok(count.finish(false));
        }
        let page = s.list_flat_page(container, prefix, false, marker.as_deref(), None).await?;
        page.blobs.iter().for_each(|b| count.add(prefix, b));
        found(count.total);
        match page.next_marker {
            Some(m) => marker = Some(m),
            None => return Ok(count.finish(true)),
        }
    }
}

#[derive(Default)]
struct Count {
    total: Total,
    folders: HashMap<String, Total>,
    types: HashMap<String, Total>,
    tiers: HashMap<String, Total>,
    /// The smallest of them on top.
    largest: BinaryHeap<Reverse<LargeFile>>,
}

impl Count {
    fn add(&mut self, prefix: &str, b: &BlobEntry) {
        if !is_file(b) {
            return;
        }
        let one = Total { files: 1, bytes: b.size };
        let path = b.name.strip_prefix(prefix).unwrap_or(&b.name);
        self.total.add(one);
        add_to(&mut self.folders, path.split_once('/').map_or("", |(folder, _)| folder), one);
        add_to(&mut self.types, &extension(path), one);
        add_to(&mut self.tiers, b.access_tier.as_deref().unwrap_or(""), one);

        let full = self.largest.len() == MAX_LARGEST;
        if full && self.largest.peek().is_some_and(|Reverse(smallest)| b.size <= smallest.size) {
            return;
        }
        if full {
            self.largest.pop();
        }
        self.largest.push(Reverse(LargeFile { size: b.size, name: b.name.clone(), last_modified_ms: b.last_modified_ms }));
    }

    fn finish(self, complete: bool) -> Usage {
        // Sorted ascending by `Reverse`, so largest first.
        let largest = self.largest.into_sorted_vec().into_iter().map(|Reverse(f)| f).collect();
        Usage {
            total: self.total,
            folders: groups(self.folders),
            types: groups(self.types),
            tiers: groups(self.tiers),
            largest,
            complete,
        }
    }
}

fn add_to(map: &mut HashMap<String, Total>, name: &str, one: Total) {
    // Names are nearly always known already; only a new one is copied.
    match map.get_mut(name) {
        Some(t) => t.add(one),
        None => _ = map.insert(name.to_owned(), one),
    }
}

fn groups(map: HashMap<String, Total>) -> Groups {
    let mut list: Vec<Group> = map.into_iter().map(|(name, total)| Group { name, total }).collect();
    list.sort_unstable_by(|a, b| {
        (b.total.bytes, b.total.files).cmp(&(a.total.bytes, a.total.files)).then_with(|| a.name.cmp(&b.name))
    });
    let smaller = list.split_off(list.len().min(MAX_GROUPS));
    let mut rest = Total::default();
    smaller.iter().for_each(|g| rest.add(g.total));
    Groups { list, more: smaller.len(), rest }
}

/// "a/Photo.JPG" -> "jpg"; empty when there is none, or it is not one that
/// says what the file is (".gitignore", "backup.20260101").
fn extension(path: &str) -> String {
    let leaf = path.rsplit('/').next().unwrap_or(path);
    match leaf.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && ext.len() <= MAX_EXTENSION
                && ext.chars().all(char::is_alphanumeric)
                && ext.chars().any(char::is_alphabetic) =>
        {
            ext.to_lowercase()
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64, tier: Option<&str>) -> BlobEntry {
        BlobEntry {
            name: name.into(),
            size,
            last_modified_ms: Some(1),
            content_type: None,
            access_tier: tier.map(str::to_owned),
            deleted: false,
            remaining_retention_days: None,
            is_directory: false,
        }
    }

    fn counted(prefix: &str, files: &[BlobEntry]) -> Usage {
        let mut c = Count::default();
        files.iter().for_each(|b| c.add(prefix, b));
        c.finish(true)
    }

    fn brief(g: &Groups) -> Vec<(&str, u64, u64)> {
        g.list.iter().map(|g| (g.name.as_str(), g.total.files, g.total.bytes)).collect()
    }

    #[test]
    fn adds_up_by_folder_type_and_tier() {
        let u = counted(
            "top/",
            &[
                file("top/a/x/1.JPG", 10, Some("Hot")),
                file("top/a/2.jpg", 20, Some("Cool")),
                file("top/b/3.txt", 40, Some("Hot")),
                file("top/README", 5, None),
                BlobEntry { is_directory: true, ..file("top/a", 0, None) },
                BlobEntry { deleted: true, ..file("top/a/gone.jpg", 999, None) },
                file("top/b/", 0, None),
            ],
        );
        assert_eq!(u.total, Total { files: 4, bytes: 75 });
        assert_eq!(brief(&u.folders), [("b", 1, 40), ("a", 2, 30), ("", 1, 5)]);
        assert_eq!(brief(&u.types), [("txt", 1, 40), ("jpg", 2, 30), ("", 1, 5)]);
        assert_eq!(brief(&u.tiers), [("Hot", 2, 50), ("Cool", 1, 20), ("", 1, 5)]);
        let names: Vec<_> = u.largest.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["top/b/3.txt", "top/a/2.jpg", "top/a/x/1.JPG", "top/README"]);
    }

    #[test]
    fn many_groups_and_files_are_cut_without_losing_the_total() {
        let files: Vec<_> = (0..500).map(|i| file(&format!("d{i}/f"), i, None)).collect();
        let u = counted("", &files);
        assert_eq!((u.folders.list.len(), u.folders.more), (MAX_GROUPS, 300));
        assert_eq!(u.folders.list[0].name, "d499");
        assert_eq!(u.folders.rest, Total { files: 300, bytes: (0..300).sum() });
        assert_eq!((u.largest.len(), u.largest[0].size, u.largest[49].size), (MAX_LARGEST, 499, 450));
    }

    #[test]
    fn only_real_extensions_count_as_a_type() {
        for (name, want) in [
            ("a.b/c", ""),
            ("x.tar.GZ", "gz"),
            (".gitignore", ""),
            ("backup.20260101", ""),
            ("Letter to Mr. Montgomery", ""),
            ("dot.", ""),
            ("song.mp3", "mp3"),
            ("x.averyveryvlong", ""),
        ] {
            assert_eq!(extension(name), want, "{name}");
        }
    }
}
