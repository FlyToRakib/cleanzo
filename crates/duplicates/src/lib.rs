//! Finds identical files: equal size, then a sampled hash, then a full BLAKE3 hash. The cleanup
//! crate compares bytes again right before it acts.

use cleanzo_domain::*;
use cleanzo_platform::dir::Entry;
use cleanzo_platform::{fs, health};
use cleanzo_safety::{Policy, Purpose};
use cleanzo_scanner::candidates::Candidate;
use cleanzo_scanner::walk::{Visitor, walk};
use parking_lot::Mutex;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const MIN_SIZE: u64 = 1 << 20;
const SAMPLE: usize = 16 * 1024;

pub struct Group {
    pub size: u64,
    /// Index 0 is the suggested copy to keep.
    pub members: Vec<Candidate>,
}

struct Collect<'a> {
    policy: &'a Policy,
    job: &'a JobToken,
    volumes: Vec<u64>,
    by_size: Mutex<HashMap<u64, Vec<Candidate>>>,
}

impl Visitor for Collect<'_> {
    type Tag = usize;

    fn folder(&self, path: &Path, tag: usize, entries: Vec<Entry>) -> Vec<(OsString, usize)> {
        let mut dirs = vec![];
        let mut files = vec![];
        let mut bytes = 0;
        let count = entries.len() as u64;
        for e in entries {
            // Duplicates of protected files are not actionable, so do not spend time reading them.
            if e.attributes & (fs::ATTR_REPARSE | fs::ATTR_CLOUD | fs::ATTR_SYSTEM | fs::ATTR_ENCRYPTED) != 0 {
                continue;
            }
            let p = path.join(&e.name);
            if e.is_dir() {
                if self.policy.check(&p.join("x"), Purpose::Manual).is_ok() || self.leads_to_allowed(&p) {
                    dirs.push((e.name, tag));
                }
            } else if e.size >= MIN_SIZE && e.file_id != 0 && self.policy.check(&p, Purpose::Manual).is_ok() {
                bytes += e.size;
                files.push(Candidate {
                    path: p,
                    identity: FileIdentity { volume: self.volumes[tag], file_id: e.file_id, size: e.size, modified: e.modified },
                });
            }
        }
        self.job.add(count, bytes);
        if !files.is_empty() {
            let mut map = self.by_size.lock();
            for f in files {
                map.entry(f.identity.size).or_default().push(f);
            }
        }
        dirs
    }

    fn inaccessible(&self, _: &Path, _: usize) {}
}

impl Collect<'_> {
    /// `C:\Users` is itself protected, but the user's own folders below it are not.
    fn leads_to_allowed(&self, p: &Path) -> bool {
        cleanzo_platform::path::is_within(&self.policy.folders().profile, p)
    }
}

pub fn find(roots: &[PathBuf], policy: &Policy, job: &JobToken) -> std::io::Result<Vec<Group>> {
    job.phase("Listing files", None);
    let mut tagged = vec![];
    let mut volumes = vec![];
    let mut slow = false;
    for (i, r) in roots.iter().enumerate() {
        let r = fs::canonical_dir(r)?;
        let info = fs::info(&r)?;
        if info.file_id == 0 {
            return Err(std::io::Error::other("this type of drive has no file IDs, which Cleanzo needs to remove copies safely"));
        }
        volumes.push(info.volume);
        slow |= health::is_rotational(&r);
        tagged.push((r, i));
    }
    let c = Collect { policy, job, volumes, by_size: Mutex::default() };
    walk(tagged, &c, job, slow);

    let mut groups: Vec<Vec<Candidate>> = c.by_size.into_inner().into_values().filter_map(distinct).collect();
    let threads = if slow { 1 } else { std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 6) };
    let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().map_err(std::io::Error::other)?;

    job.phase("Comparing samples", Some(groups.iter().map(|g| g.len() as u64).sum()));
    groups = pool.install(|| groups.into_par_iter().flat_map_iter(|g| split(g, job, sample_hash)).collect());
    job.phase("Verifying full content", Some(groups.iter().map(|g| g.len() as u64).sum()));
    groups = pool.install(|| groups.into_par_iter().flat_map_iter(|g| split(g, job, full_hash)).collect());

    let mut out: Vec<Group> = groups
        .into_iter()
        .map(|mut members| {
            // Suggest keeping the oldest copy; the shortest path breaks ties.
            members.sort_by_key(|m| (m.identity.modified, m.path.as_os_str().len(), m.path.clone()));
            Group { size: members[0].identity.size, members }
        })
        .collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.size * (g.members.len() as u64 - 1)));
    Ok(out)
}

/// Drop extra names of one physical file. Hard links and overlapping roots free nothing.
fn distinct(mut g: Vec<Candidate>) -> Option<Vec<Candidate>> {
    let mut seen = HashSet::new();
    g.retain(|c| seen.insert((c.identity.volume, c.identity.file_id)));
    (g.len() > 1).then_some(g)
}

fn split(g: Vec<Candidate>, job: &JobToken, hash: fn(&Candidate, &JobToken) -> Option<[u8; 32]>) -> Vec<Vec<Candidate>> {
    let mut map: HashMap<[u8; 32], Vec<Candidate>> = HashMap::new();
    for c in g {
        if job.cancelled() {
            // An unverified group must never be shown as duplicates.
            return vec![];
        }
        if let Some(h) = hash(&c, job) {
            map.entry(h).or_default().push(c);
        }
        job.add(1, 0);
    }
    map.into_values().filter(|v| v.len() > 1).collect()
}

fn open_same(c: &Candidate) -> Option<std::fs::File> {
    let f = fs::open_read(&c.path).ok()?;
    let i = fs::query(&f).ok()?;
    let same = i.file_id == c.identity.file_id && i.size == c.identity.size && i.modified == c.identity.modified;
    (same && i.attributes & fs::ATTR_CLOUD == 0).then_some(f)
}

fn sample_hash(c: &Candidate, _: &JobToken) -> Option<[u8; 32]> {
    let mut f = open_same(c)?;
    let mut buf = vec![0u8; SAMPLE];
    let mut h = blake3::Hasher::new();
    for at in [0, c.identity.size / 2, c.identity.size.saturating_sub(SAMPLE as u64)] {
        f.seek(SeekFrom::Start(at)).ok()?;
        let n = f.read(&mut buf).ok()?;
        h.update(&buf[..n]);
    }
    Some(h.finalize().into())
}

fn full_hash(c: &Candidate, job: &JobToken) -> Option<[u8; 32]> {
    let mut f = open_same(c)?;
    let mut buf = vec![0u8; 1 << 20];
    let mut h = blake3::Hasher::new();
    loop {
        if job.cancelled() {
            return None;
        }
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        job.add(0, n as u64);
    }
    Some(h.finalize().into())
}
