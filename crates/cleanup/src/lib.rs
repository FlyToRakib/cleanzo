//! The only crate that changes the disk.
//!
//! For every item: policy check, pin all parent folders, open the target exclusively, verify it
//! is the scanned object at the expected real path, then act through that same handle.

pub mod quarantine;

use cleanzo_domain::*;
use cleanzo_persistence::Store;
use cleanzo_platform::chain::ChainLock;
use cleanzo_platform::fs::{self, FileInfo};
use cleanzo_platform::path::key;
use cleanzo_platform::tree::{self, TreeFacts};
use cleanzo_platform::{recycle, volumes};
use cleanzo_safety::{Policy, Purpose, is_sensitive_name};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const BATCH: usize = 256;

/// Attributes that always stop an automatic action.
const UNSAFE: u32 = fs::ATTR_REPARSE | fs::ATTR_CLOUD | fs::ATTR_SYNC | fs::ATTR_SYSTEM | fs::ATTR_READONLY | fs::ATTR_ENCRYPTED;

#[derive(Debug, Clone)]
pub struct Target {
    pub path: PathBuf,
    pub identity: FileIdentity,
    pub purpose: Purpose,
    pub reason: Arc<str>,
    /// Index into the caller's groups, used by the live condition check.
    pub group: usize,
    /// Set for leftover folders: what the whole tree looked like when it was reviewed.
    pub tree: Option<TreeFacts>,
    /// Set for duplicates: the copy that must still exist, byte for byte.
    pub keeper: Option<(PathBuf, FileIdentity)>,
    /// Folders below this one that end up empty go too. Set for temporary files only.
    pub tidy_below: Option<Arc<Path>>,
}

/// (volume, file ID) of every item that is gone from its place.
pub type Removed = HashSet<(u64, u128)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done(u64),
    Skipped(String),
    Failed(String),
}

fn skip<T>(why: impl Into<String>) -> Result<T, Outcome> {
    Err(Outcome::Skipped(why.into()))
}

/// Plain-language reason for an operating system error.
fn explain(e: &io::Error) -> Outcome {
    match e.raw_os_error() {
        Some(2 | 3) => Outcome::Skipped("Already gone".into()),
        Some(32 | 33) => Outcome::Skipped("In use by another program".into()),
        Some(5) => Outcome::Skipped("Access denied by Windows".into()),
        Some(17) => Outcome::Skipped("On a different drive".into()),
        Some(80 | 183) => Outcome::Skipped("Something already exists at that location".into()),
        Some(112) => Outcome::Failed("The drive is full".into()),
        _ if e.kind() == io::ErrorKind::InvalidInput => Outcome::Skipped("A parent folder is a link".into()),
        _ => Outcome::Failed(e.to_string()),
    }
}

pub struct Executor<'a> {
    pub policy: &'a Policy,
    pub store: &'a Store,
    pub job: &'a JobToken,
    pub settings: &'a Settings,
    /// Live check per group, for example "the browser is open again".
    pub blocked_now: &'a dyn Fn(usize) -> Option<String>,
}

impl Executor<'_> {
    pub fn run(&self, plan_id: &str, action: Action, mut targets: Vec<Target>) -> Result<(CleanupReport, Removed)> {
        // Same-folder neighbours share pinned parents, which makes large caches fast.
        targets.sort_by(|a, b| a.path.parent().cmp(&b.path.parent()).then_with(|| a.path.cmp(&b.path)));
        self.job.phase(
            match action {
                Action::DeletePermanently => "Deleting",
                Action::Quarantine => "Moving to quarantine",
                Action::RecycleBin => "Moving to the Recycle Bin",
            },
            Some(targets.len() as u64),
        );
        let roots: BTreeSet<PathBuf> = targets.iter().filter_map(|t| t.path.ancestors().last().map(Into::into)).collect();
        let free = || roots.iter().filter_map(|r| volumes::space(r).ok()).map(|(_, f)| f).sum::<u64>();
        let free_before = free();
        let mut report = CleanupReport {
            action,
            finished_ms: 0,
            removed_count: 0,
            removed_bytes: 0,
            skipped_count: 0,
            failed_count: 0,
            free_before,
            free_after: 0,
            cancelled: false,
            reasons: vec![],
            next_scan_id: None,
        };
        let mut removed = Removed::new();
        let mut emptied: BTreeSet<(usize, PathBuf)> = BTreeSet::new();
        let mut reasons: BTreeMap<String, (u64, String)> = BTreeMap::new();
        let mut chain = ChainLock::default();
        let mut journal_error = None;

        for batch in targets.chunks(BATCH) {
            if self.job.cancelled() {
                report.cancelled = true;
                break;
            }
            let paths: Vec<_> = batch.iter().map(|t| t.path.to_string_lossy().into_owned()).collect();
            let ids = self
                .store
                .journal_intent(plan_id, action_name(action), &paths)
                .map_err(|e| AppError::Internal(format!("Cleaning stopped because the safety journal failed: {e}")));
            let ids = match ids {
                Ok(ids) => ids,
                Err(e) => {
                    journal_error = Some(e);
                    break;
                }
            };
            let mut vault = match action {
                Action::Quarantine => match quarantine::Vault::open(self, plan_id, batch) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        let all: Vec<_> = ids.iter().map(|id| (*id, "cancelled", e.to_string())).collect();
                        let _ = self.store.journal_result(&all);
                        journal_error = Some(e);
                        break;
                    }
                },
                _ => None,
            };
            let mut results = Vec::with_capacity(batch.len());
            let mut blocked: Option<(usize, Option<String>)> = None;
            for (n, (t, id)) in batch.iter().zip(ids).enumerate() {
                if self.job.cancelled() {
                    report.cancelled = true;
                    results.push((id, "cancelled", String::new()));
                    continue;
                }
                // Refreshed per group and per batch, so an app opened mid-run stops its group.
                if blocked.as_ref().is_none_or(|(g, _)| *g != t.group) {
                    blocked = Some((t.group, (self.blocked_now)(t.group)));
                }
                let outcome = match &blocked {
                    Some((_, Some(why))) => Outcome::Skipped(why.clone()),
                    _ => self.one(action, t, &mut chain, vault.as_mut().map(|v| (v, n))).unwrap_or_else(|o| o),
                };
                self.job.add(1, t.identity.size);
                let (state, note) = match outcome {
                    Outcome::Done(bytes) => {
                        report.removed_count += 1;
                        report.removed_bytes += bytes;
                        removed.insert((t.identity.volume, t.identity.file_id));
                        if let (Some(top), Action::DeletePermanently) = (&t.tidy_below, action) {
                            let above = t.path.ancestors().skip(1).take_while(|d| *d != &**top && d.starts_with(top));
                            emptied.extend(above.map(|d| (d.components().count(), d.to_path_buf())));
                        }
                        results.push((id, "done", String::new()));
                        continue;
                    }
                    Outcome::Skipped(w) => {
                        report.skipped_count += 1;
                        ("skipped", w)
                    }
                    Outcome::Failed(w) => {
                        report.failed_count += 1;
                        ("failed", w)
                    }
                };
                let r = reasons.entry(note.clone()).or_insert_with(|| (0, t.path.to_string_lossy().into_owned()));
                r.0 += 1;
                results.push((id, state, note));
            }
            let settled = vault.map_or(Ok(()), |v| v.settle(self.store));
            if let Err(e) = settled.and_then(|()| self.store.journal_result(&results)) {
                journal_error = Some(AppError::Internal(format!("Cleaning stopped because the safety journal failed: {e}")));
                break;
            }
        }
        for (_, dir) in emptied.iter().rev() {
            self.remove_empty(dir, &mut chain);
        }
        chain.release();
        if let Some(e) = journal_error {
            return Err(e);
        }
        report.free_after = free();
        report.finished_ms = now_ms();
        report.reasons = reasons.into_iter().map(|(reason, (count, example))| SkipReason { reason, count, example }).collect();
        report.reasons.sort_by_key(|r| std::cmp::Reverse(r.count));
        Ok((report, removed))
    }

    /// Remove a folder this run emptied. Windows itself refuses while anything is left inside, so
    /// no content can be lost, and a folder that stays is not worth reporting.
    fn remove_empty(&self, dir: &Path, chain: &mut ChainLock) {
        let mut attempt = || -> io::Result<()> {
            let (Ok(()), Some(parent)) = (self.policy.check(dir, Purpose::Cache), dir.parent()) else { return Ok(()) };
            chain.pin(parent)?;
            let h = fs::open_dir_delete(dir)?;
            let i = fs::query(&h)?;
            if i.is_dir() && i.attributes & UNSAFE == 0 && key(&fs::final_path(&h)?) == key(dir) {
                fs::delete_by_handle(&h)?;
            }
            Ok(())
        };
        let _ = attempt();
    }

    fn one(
        &self,
        action: Action,
        t: &Target,
        chain: &mut ChainLock,
        vault: Option<(&mut quarantine::Vault, usize)>,
    ) -> Result<Outcome, Outcome> {
        // Which purpose may use which action is fixed here, not chosen by callers.
        let allowed = match t.purpose {
            Purpose::Cache => action != Action::RecycleBin && t.tree.is_none(),
            Purpose::Leftover => action == Action::Quarantine && t.tree.is_some(),
            Purpose::Manual => action == Action::RecycleBin && t.tree.is_none(),
        };
        if !allowed {
            return skip("This action is not allowed for this kind of item");
        }
        self.policy.check(&t.path, t.purpose).or_else(|d| skip(format!("Protected: {}", d.0)))?;
        let parent = t.path.parent().ok_or(Outcome::Skipped("Not a file".into()))?;
        chain.pin(parent).map_err(|e| explain(&e))?;
        match action {
            Action::DeletePermanently => {
                let h = fs::open_exclusive_delete(&t.path).map_err(|e| explain(&e))?;
                verify_file(&h, t, UNSAFE)?;
                no_hidden_streams(&h)?;
                fs::delete_by_handle(&h).map_err(|e| explain(&e))?;
                Ok(Outcome::Done(t.identity.size))
            }
            Action::Quarantine => match vault {
                Some((v, n)) => quarantine_one(v, n, t),
                None => skip("Quarantine is not available"),
            },
            Action::RecycleBin => recycle_one(t),
        }
    }
}

fn quarantine_one(vault: &mut quarantine::Vault, n: usize, t: &Target) -> Result<Outcome, Outcome> {
    let (handle, bytes) = match &t.tree {
        Some(reviewed) => {
            let h = fs::open_dir_delete(&t.path).map_err(|e| explain(&e))?;
            let i = verify_place(&h, t)?;
            if !i.is_dir() || i.attributes & (UNSAFE & !fs::ATTR_READONLY) != 0 {
                return skip("Not a plain folder any more");
            }
            let now = tree::measure(&t.path, &is_sensitive_name).map_err(|e| explain(&e))?;
            if now != *reviewed {
                return skip("Changed since the scan");
            }
            (h, now.bytes)
        }
        None => {
            let h = fs::open_exclusive_delete(&t.path).map_err(|e| explain(&e))?;
            verify_file(&h, t, UNSAFE)?;
            (h, t.identity.size)
        }
    };
    vault.take(n, &handle, t.identity.volume, bytes)?;
    Ok(Outcome::Done(bytes))
}

fn action_name(a: Action) -> &'static str {
    match a {
        Action::DeletePermanently => "delete",
        Action::Quarantine => "quarantine",
        Action::RecycleBin => "recycle",
    }
}

/// The handle must be the scanned object, at the path we think it is.
fn verify_place(h: &std::os::windows::io::OwnedHandle, t: &Target) -> Result<FileInfo, Outcome> {
    let real = fs::final_path(h).map_err(|e| explain(&e))?;
    if key(&real) != key(&t.path) {
        return skip("Its real location is different");
    }
    let i = fs::query(h).map_err(|e| explain(&e))?;
    if (i.volume, i.file_id, i.modified) != (t.identity.volume, t.identity.file_id, t.identity.modified) || t.identity.file_id == 0 {
        return skip("Changed since the scan");
    }
    Ok(i)
}

fn verify_file(h: &std::os::windows::io::OwnedHandle, t: &Target, unsafe_attributes: u32) -> Result<(), Outcome> {
    let i = verify_place(h, t)?;
    if i.is_dir() || i.size != t.identity.size {
        return skip("Changed since the scan");
    }
    if i.attributes & unsafe_attributes != 0 {
        return skip("Has protected attributes");
    }
    if i.links != 1 {
        return skip("Shared by several hard links");
    }
    Ok(())
}

/// Extra data streams may hold content the user never saw in the review.
fn no_hidden_streams(h: &std::os::windows::io::OwnedHandle) -> Result<(), Outcome> {
    let extra = fs::extra_streams(h).map_err(|e| explain(&e))?;
    if extra.iter().all(|s| s.eq_ignore_ascii_case(":Zone.Identifier:$DATA")) { Ok(()) } else { skip("Has extra data attached") }
}

fn recycle_one(t: &Target) -> Result<Outcome, Outcome> {
    const MANUAL_UNSAFE: u32 = fs::ATTR_REPARSE | fs::ATTR_CLOUD | fs::ATTR_SYNC | fs::ATTR_SYSTEM | fs::ATTR_ENCRYPTED;
    // Attribute-only handle: it does not block the Shell and follows the file to its new place.
    let watch = fs::open_metadata(&t.path).map_err(|e| explain(&e))?;
    verify_file(&watch, t, MANUAL_UNSAFE)?;
    // Proves no other program has it open. Released before the Shell needs the file.
    drop(fs::open_exclusive_delete(&t.path).map_err(|e| explain(&e))?);

    // The keeper stays open and locked against change until the duplicate is gone.
    let _keeper = match &t.keeper {
        Some((path, identity)) => Some(verified_keeper(t, path, identity)?),
        None => None,
    };
    let sent = recycle::send(&t.path);
    let now_at = fs::final_path(&watch).map_err(|e| explain(&e))?;
    if key(&now_at).contains(r"\$recycle.bin\") {
        return Ok(Outcome::Done(t.identity.size));
    }
    match sent {
        Err(e) if key(&now_at) == key(&t.path) => skip(e.to_string()),
        Err(e) => Err(Outcome::Failed(e.to_string())),
        Ok(()) if key(&now_at) == key(&t.path) => skip("Windows did not move it to the Recycle Bin"),
        Ok(()) => Err(Outcome::Failed(format!("Could not confirm it reached the Recycle Bin (now at {})", now_at.display()))),
    }
}

fn verified_keeper(t: &Target, path: &Path, identity: &FileIdentity) -> Result<std::fs::File, Outcome> {
    let Ok(mut keep) = fs::open_read_pinned(path) else { return skip("The copy to keep is missing or in use") };
    let i = fs::query(&keep).map_err(|e| explain(&e))?;
    if (i.volume, i.file_id, i.size, i.modified) != (identity.volume, identity.file_id, identity.size, identity.modified) {
        return skip("The copy to keep has changed");
    }
    if (i.volume, i.file_id) == (t.identity.volume, t.identity.file_id) {
        return skip("Both names are the same file");
    }
    let mut other = fs::open_read_pinned(&t.path).map_err(|e| explain(&e))?;
    let (mut a, mut b) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    let mut left = identity.size;
    while left > 0 {
        let n = left.min(a.len() as u64) as usize;
        keep.read_exact(&mut a[..n]).and_then(|()| other.read_exact(&mut b[..n])).map_err(|e| explain(&e))?;
        if a[..n] != b[..n] {
            return skip("Not identical to the copy to keep");
        }
        left -= n as u64;
    }
    Ok(keep)
}
