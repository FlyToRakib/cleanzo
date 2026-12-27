//! Whole-folder storage analysis: folder tree, file types and the largest files.
//!
//! This crate only builds the result. The engine decides whether to keep it on disk.

use crate::walk::{Visitor, walk};
use cleanzo_domain::*;
use cleanzo_platform::{dir::Entry, fs, health};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Files smaller than this are counted but not listed one by one.
pub const LISTED_FILE_MIN: u64 = 1 << 20;
const LISTED_FILE_CAP: usize = 100_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Folder {
    pub name: OsString,
    pub parent: u32,
    pub own_bytes: u64,
    pub own_files: u64,
    /// Totals including everything below.
    pub bytes: u64,
    pub allocated: u64,
    pub files: u64,
    pub folders: u64,
    /// Size at the previous scan, once compared. Zero when the folder is new.
    pub before: Option<u64>,
    /// Follows from `parent`, so it is not stored.
    #[serde(skip)]
    pub children: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BigFile {
    pub name: OsString,
    pub folder: u32,
    pub identity: FileIdentity,
    pub attributes: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Analysis {
    pub root: PathBuf,
    /// Index 0 is the root. A parent always comes before its children.
    pub folders: Vec<Folder>,
    /// Largest first.
    pub files: Vec<BigFile>,
    pub types: Vec<TypeUsage>,
    pub inaccessible: u64,
    pub links_skipped: u64,
    pub cloud_only: u64,
    pub hard_link_bytes: u64,
    pub cancelled: bool,
}

const TYPES: &[(&str, &[&str])] = &[
    ("Video", &["mp4", "mkv", "avi", "mov", "wmv", "webm", "m4v", "flv", "ts", "mpg", "mpeg"]),
    ("Images", &["jpg", "jpeg", "png", "gif", "bmp", "webp", "heic", "tif", "tiff", "raw", "cr2", "nef", "arw", "dng", "psd", "svg"]),
    ("Audio", &["mp3", "wav", "flac", "aac", "ogg", "m4a", "wma", "opus"]),
    ("Documents", &["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md", "csv", "epub", "odt", "rtf"]),
    ("Archives", &["zip", "rar", "7z", "tar", "gz", "xz", "bz2", "zst", "cab", "tgz"]),
    ("Disk images", &["iso", "vhd", "vhdx", "vmdk", "vdi", "img", "qcow2", "wim", "esd"]),
    ("Apps and libraries", &["exe", "dll", "msi", "msix", "appx", "sys", "lib", "pdb", "node", "jar", "apk", "whl"]),
    (
        "Data and packs",
        &[
            "db",
            "sqlite",
            "bin",
            "dat",
            "pak",
            "bundle",
            "vpk",
            "ucas",
            "utoc",
            "assets",
            "log",
            "json",
            "xml",
            "safetensors",
            "gguf",
            "onnx",
            "pt",
        ],
    ),
];

fn type_index(name: &std::ffi::OsStr) -> usize {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    TYPES.iter().position(|(_, list)| list.contains(&ext.as_str())).unwrap_or(TYPES.len())
}

fn type_name(i: usize) -> &'static str {
    TYPES.get(i).map_or("Other", |t| t.0)
}

const SHARDS: usize = 64;

struct Collector<'a> {
    job: &'a JobToken,
    volume: u64,
    folders: Mutex<Vec<Folder>>,
    files: Mutex<BinaryHeap<Reverse<(u64, u64)>>>,
    listed: Mutex<Vec<BigFile>>,
    seen: Vec<Mutex<HashSet<u64>>>,
    types: Vec<(AtomicU64, AtomicU64)>,
    inaccessible: AtomicU64,
    links: AtomicU64,
    cloud: AtomicU64,
    hard: AtomicU64,
}

impl Collector<'_> {
    /// False when this physical file was already counted through another hard link.
    fn first_sight(&self, file_id: u128) -> bool {
        let id = file_id as u64 ^ (file_id >> 64) as u64;
        id == 0 || self.seen[(id.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize].lock().insert(id)
    }
}

impl Visitor for Collector<'_> {
    type Tag = u32;

    fn folder(&self, _: &Path, tag: u32, entries: Vec<Entry>) -> Vec<(OsString, u32)> {
        let (mut bytes, mut allocated, mut files) = (0u64, 0u64, 0u64);
        let mut types = [(0u64, 0u64); TYPES.len() + 1];
        let mut dirs = vec![];
        let mut big = vec![];
        for e in entries {
            // Cloud files carry a reparse tag too, so test for them first.
            if !e.is_dir() && e.is_cloud() {
                self.cloud.fetch_add(1, Relaxed);
            } else if e.is_reparse() && e.attributes & fs::ATTR_SYNC == 0 {
                self.links.fetch_add(1, Relaxed);
            } else if e.is_dir() {
                dirs.push(e.name);
            } else {
                files += 1;
                if e.size > 0 && !self.first_sight(e.file_id) {
                    self.hard.fetch_add(e.size, Relaxed);
                    continue;
                }
                bytes += e.size;
                allocated += e.allocated;
                let t = &mut types[type_index(&e.name)];
                t.0 += e.size;
                t.1 += 1;
                if e.size >= LISTED_FILE_MIN {
                    big.push(BigFile {
                        name: e.name,
                        folder: tag,
                        identity: FileIdentity { volume: self.volume, file_id: e.file_id, size: e.size, modified: e.modified },
                        attributes: e.attributes,
                    });
                }
            }
        }
        for (total, (b, n)) in self.types.iter().zip(types) {
            if n > 0 {
                total.0.fetch_add(b, Relaxed);
                total.1.fetch_add(n, Relaxed);
            }
        }
        if !big.is_empty() {
            self.keep_largest(big);
        }
        self.job.add(files, bytes);
        let mut all = self.folders.lock();
        let first = all.len() as u32;
        let me = &mut all[tag as usize];
        (me.own_bytes, me.own_files) = (bytes, files);
        (me.bytes, me.allocated, me.files) = (bytes, allocated, files);
        me.children = (first..first + dirs.len() as u32).collect();
        dirs.into_iter()
            .enumerate()
            .map(|(i, name)| {
                all.push(new_folder(name.clone(), tag));
                (name, first + i as u32)
            })
            .collect()
    }

    fn inaccessible(&self, _: &Path, _: u32) {
        self.inaccessible.fetch_add(1, Relaxed);
    }
}

impl Collector<'_> {
    fn keep_largest(&self, big: Vec<BigFile>) {
        let mut heap = self.files.lock();
        let mut listed = self.listed.lock();
        for f in big {
            let slot = if listed.len() < LISTED_FILE_CAP {
                listed.push(f);
                listed.len() - 1
            } else if heap.peek().is_some_and(|Reverse((size, _))| *size < f.identity.size) {
                let Some(Reverse((_, slot))) = heap.pop() else { continue };
                listed[slot as usize] = f;
                slot as usize
            } else {
                continue;
            };
            heap.push(Reverse((listed[slot].identity.size, slot as u64)));
        }
    }
}

fn new_folder(name: OsString, parent: u32) -> Folder {
    Folder { name, parent, own_bytes: 0, own_files: 0, bytes: 0, allocated: 0, files: 0, folders: 0, before: None, children: vec![] }
}

pub fn analyze(root: &Path, job: &JobToken) -> std::io::Result<Analysis> {
    let root = fs::canonical_dir(root)?;
    let volume = fs::info(&root)?.volume;
    job.phase("Measuring folders", None);
    let c = Collector {
        job,
        volume,
        folders: Mutex::new(vec![new_folder(root.as_os_str().to_owned(), 0)]),
        files: Mutex::default(),
        listed: Mutex::default(),
        seen: (0..SHARDS).map(|_| Mutex::default()).collect(),
        types: (0..=TYPES.len()).map(|_| Default::default()).collect(),
        inaccessible: AtomicU64::new(0),
        links: AtomicU64::new(0),
        cloud: AtomicU64::new(0),
        hard: AtomicU64::new(0),
    };
    walk(vec![(root.clone(), 0)], &c, job, health::is_rotational(&root));
    let mut folders = c.folders.into_inner();
    if folders.len() == 1 && c.inaccessible.load(Relaxed) == 1 {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "Windows did not let Cleanzo read it"));
    }
    // Children always follow their parent, so one backwards pass adds every total up.
    for i in (1..folders.len()).rev() {
        let f = &folders[i];
        let (bytes, allocated, files, count, parent) = (f.bytes, f.allocated, f.files, f.folders + 1, f.parent as usize);
        let p = &mut folders[parent];
        p.bytes += bytes;
        p.allocated += allocated;
        p.files += files;
        p.folders += count;
    }
    let mut files = c.listed.into_inner();
    files.sort_unstable_by_key(|f| Reverse(f.identity.size));
    let mut types: Vec<TypeUsage> = c
        .types
        .iter()
        .enumerate()
        .map(|(i, t)| TypeUsage { name: type_name(i).into(), bytes: t.0.load(Relaxed), files: t.1.load(Relaxed) })
        .filter(|t| t.files > 0)
        .collect();
    types.sort_by_key(|t| Reverse(t.bytes));
    Ok(Analysis {
        root,
        folders,
        files,
        types,
        inaccessible: c.inaccessible.into_inner(),
        links_skipped: c.links.into_inner(),
        cloud_only: c.cloud.into_inner(),
        hard_link_bytes: c.hard.into_inner(),
        cancelled: job.cancelled(),
    })
}

impl Analysis {
    pub fn folder_path(&self, mut id: u32) -> PathBuf {
        let mut names = vec![];
        while id != 0 {
            let f = &self.folders[id as usize];
            names.push(&f.name);
            id = f.parent;
        }
        let mut p = self.root.clone();
        p.extend(names.into_iter().rev());
        p
    }

    /// Rebuild child lists after loading. False when the data does not form a valid tree.
    pub fn relink(&mut self) -> bool {
        let n = self.folders.len();
        if n == 0 || self.files.iter().any(|f| f.folder as usize >= n) {
            return false;
        }
        for i in 1..n {
            let parent = self.folders[i].parent as usize;
            if parent >= i {
                return false;
            }
            self.folders[parent].children.push(i as u32);
        }
        true
    }

    /// Note how much each folder held in an earlier scan of the same place.
    pub fn compare_with(&mut self, old: &Self) {
        // Pairs of (new folder, same folder in the old scan). No match means it is new.
        let mut stack = vec![(0u32, Some(0u32))];
        while let Some((new, was)) = stack.pop() {
            self.folders[new as usize].before = Some(was.map_or(0, |w| old.folders[w as usize].bytes));
            let names: HashMap<&OsString, u32> = was
                .map(|w| old.folders[w as usize].children.iter().map(|c| (&old.folders[*c as usize].name, *c)).collect())
                .unwrap_or_default();
            stack.extend(self.folders[new as usize].children.iter().map(|c| (*c, names.get(&self.folders[*c as usize].name).copied())));
        }
    }

    /// Take files that were just cleaned out of every total.
    pub fn without(mut self, gone: &HashSet<(u64, u128)>) -> Self {
        let (cleaned, kept) =
            std::mem::take(&mut self.files).into_iter().partition(|f| gone.contains(&(f.identity.volume, f.identity.file_id)));
        self.files = kept;
        let cleaned: Vec<BigFile> = cleaned;
        for f in cleaned {
            let size = f.identity.size;
            let kind = type_name(type_index(&f.name));
            if let Some(t) = self.types.iter_mut().find(|t| t.name == kind) {
                t.bytes = t.bytes.saturating_sub(size);
                t.files = t.files.saturating_sub(1);
            }
            let own = &mut self.folders[f.folder as usize];
            own.own_bytes = own.own_bytes.saturating_sub(size);
            own.own_files = own.own_files.saturating_sub(1);
            let mut at = f.folder;
            loop {
                let d = &mut self.folders[at as usize];
                d.bytes = d.bytes.saturating_sub(size);
                d.allocated = d.allocated.saturating_sub(size);
                d.files = d.files.saturating_sub(1);
                if at == 0 {
                    break;
                }
                at = d.parent;
            }
        }
        self
    }

    pub fn file_path(&self, f: &BigFile) -> PathBuf {
        self.folder_path(f.folder).join(&f.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_links_and_hard_links() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        std::fs::create_dir_all(r.join("a/b")).unwrap();
        std::fs::write(r.join("a/x.mp4"), vec![1; 3 << 20]).unwrap();
        std::fs::write(r.join("a/b/y.txt"), vec![1; 1000]).unwrap();
        std::fs::hard_link(r.join("a/x.mp4"), r.join("a/b/same.mp4")).unwrap();
        // A loop back to the root must not be followed.
        assert!(
            std::process::Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(r.join("a").join("loop"))
                .arg(r)
                .output()
                .unwrap()
                .status
                .success()
        );
        let a = analyze(r, &JobToken::default()).unwrap();
        assert_eq!(a.folders[0].bytes, (3 << 20) + 1000);
        assert_eq!((a.folders[0].files, a.folders[0].folders), (3, 2));
        assert_eq!((a.links_skipped, a.hard_link_bytes), (1, 3 << 20));
        assert_eq!(a.files.len(), 1);
        assert!(a.file_path(&a.files[0]).exists());
        assert_eq!(a.types[0].name, "Video");
    }

    #[test]
    fn cancelled_scan_stops() {
        let job = JobToken::default();
        job.cancel();
        let a = analyze(tempfile::tempdir().unwrap().path(), &job).unwrap();
        assert!(a.cancelled && a.folders.len() == 1);
    }
}
