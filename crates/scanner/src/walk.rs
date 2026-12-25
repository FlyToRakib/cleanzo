//! Bounded parallel traversal. Links are never followed and cloud files are never opened.

use cleanzo_domain::JobToken;
use cleanzo_platform::dir::{self, Entry};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub trait Visitor: Sync {
    /// Value handed from a folder to its subfolders.
    type Tag: Copy + Send;
    /// Handle one listed folder and return the subfolders to enter.
    fn folder(&self, path: &Path, tag: Self::Tag, entries: Vec<Entry>) -> Vec<(OsString, Self::Tag)>;
    /// The folder could not be listed. It is unknown, not empty.
    fn inaccessible(&self, path: &Path, tag: Self::Tag);
}

pub fn walk<V: Visitor>(roots: Vec<(PathBuf, V::Tag)>, visitor: &V, job: &JobToken, rotational: bool) {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    // Hard disks seek, so more threads make them slower. SSDs gain little past eight.
    let threads = if rotational { 2 } else { cores.clamp(2, 8) };
    let Ok(pool) = rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("scan-{i}")).build() else {
        return;
    };
    pool.scope(|s| {
        for (path, tag) in roots {
            s.spawn(move |s| visit(s, path, tag, visitor, job));
        }
    });
}

fn visit<'s, V: Visitor>(s: &rayon::Scope<'s>, path: PathBuf, tag: V::Tag, v: &'s V, job: &'s JobToken) {
    if job.cancelled() {
        return;
    }
    match dir::read(&path) {
        Ok(entries) => {
            for (name, tag) in v.folder(&path, tag, entries) {
                let child = path.join(name);
                s.spawn(move |s| visit(s, child, tag, v, job));
            }
        }
        Err(_) => v.inaccessible(&path, tag),
    }
}
