//! Read-only facts about a whole folder, used to decide on and later re-verify leftovers.

use crate::{WinResult, dir, fs};
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TreeFacts {
    pub files: u64,
    pub bytes: u64,
    pub newest: i64,
    pub has_links: bool,
    pub has_cloud: bool,
    pub has_programs: bool,
    pub has_sensitive: bool,
}

/// Measure a folder completely, or fail. A partial answer would not be safe to act on.
pub fn measure(root: &Path, sensitive: &dyn Fn(&str) -> bool) -> WinResult<TreeFacts> {
    let mut t = TreeFacts::default();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in dir::read(&d)? {
            t.newest = t.newest.max(e.modified).max(e.created);
            t.has_cloud |= e.attributes & (fs::ATTR_CLOUD | fs::ATTR_SYNC) != 0;
            t.has_sensitive |= e.name.to_str().is_none_or(sensitive);
            if e.is_reparse() {
                t.has_links = true;
            } else if e.is_dir() {
                stack.push(d.join(&e.name));
            } else {
                t.files += 1;
                t.bytes += e.size;
                let ext = Path::new(&e.name).extension().unwrap_or_default().to_string_lossy().to_lowercase();
                t.has_programs |= matches!(ext.as_str(), "exe" | "msi" | "sys" | "com");
            }
        }
    }
    Ok(t)
}
