//! Finding files by name anywhere under a folder.

use serde::Serialize;

use crate::storage::{BlobEntry, Result, Storage};

/// One step of a search: the matches in one page of the listing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    pub matches: Vec<BlobEntry>,
    /// Names looked at in this step.
    pub scanned: u64,
    /// Pass back as `marker` to go on; `None` when everything was searched.
    pub next_marker: Option<String>,
}

/// Search the next page of everything under `prefix` for `query`. The caller
/// repeats this until `next_marker` is `None`, and stops by not asking again.
pub async fn search_page(
    s: &dyn Storage,
    container: &str,
    prefix: &str,
    query: &str,
    marker: Option<&str>,
) -> Result<SearchPage> {
    let pattern = Pattern::new(query);
    let page = s.list_flat_page(container, prefix, false, marker, None).await?;
    let scanned = page.blobs.len() as u64;
    let matches = page
        .blobs
        .into_iter()
        // Names ending in "/" are folder markers (S3 consoles create them).
        .filter(|b| !b.is_directory && !b.deleted && !b.name.ends_with('/'))
        .filter(|b| pattern.matches(b.name.strip_prefix(prefix).unwrap_or(&b.name)))
        .collect();
    Ok(SearchPage { matches, scanned, next_marker: page.next_marker })
}

/// What the user typed. Upper and lower case are the same. Plain text matches
/// anywhere in the file name; `*` and `?` make it a pattern for the whole
/// name; with a `/` in it, the path below the searched folder is used instead.
struct Pattern {
    text: String,
    wildcards: bool,
    whole_path: bool,
}

impl Pattern {
    fn new(query: &str) -> Self {
        let text = query.trim().to_lowercase();
        Self { wildcards: text.contains(['*', '?']), whole_path: text.contains('/'), text }
    }

    fn matches(&self, path: &str) -> bool {
        let subject = if self.whole_path { path } else { path.rsplit('/').next().unwrap_or(path) }.to_lowercase();
        if self.wildcards {
            glob(&self.text.chars().collect::<Vec<_>>(), &subject.chars().collect::<Vec<_>>())
        } else {
            subject.contains(&self.text)
        }
    }
}

/// `*` = any run of characters, `?` = any one. Linear backtracking to the
/// latest `*` only, so no pattern is slow.
fn glob(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if let Some((sp, st)) = star {
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        let m = |q: &str, path: &str| Pattern::new(q).matches(path);
        assert!(m("report", "2024/Annual Report.pdf"));
        assert!(m(" REPORT ", "2024/annual report.pdf"));
        assert!(!m("2024", "2024/annual.pdf"), "folders are not part of the name");
        assert!(m("2024/ann", "2024/annual.pdf"), "a slash searches the path");
        assert!(m("*.pdf", "a/b.PDF"));
        assert!(!m("*.pdf", "a/b.pdf.txt"));
        assert!(m("img_????.jpg", "x/IMG_0042.jpg"));
        assert!(!m("img_????.jpg", "x/IMG_42.jpg"));
        assert!(m("a*b*c", "aXXbYYbZc"));
        assert!(!m("a*b*c", "aXXbYY"));
        assert!(m("É*", "été.txt"));
    }
}
