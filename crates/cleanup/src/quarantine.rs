//! Quarantine storage: `<own data>\quarantine\<batch>\<entry>`.
//!
//! Every batch also has a manifest that says where each entry came from. It is written before
//! anything moves, so items can be restored even if the database is lost.

use crate::{Executor, Target, explain, skip};
use cleanzo_domain::*;
use cleanzo_persistence::{QuarantineRow, Store};
use cleanzo_platform::chain::ChainLock;
use cleanzo_platform::path::{is_below, key};
use cleanzo_platform::{dir, fs};
use cleanzo_safety::Policy;
use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::Outcome;

const MANIFEST: &str = "manifest.jsonl";

fn root(own_data: &Path) -> PathBuf {
    own_data.join("quarantine")
}

/// IDs become folder names, so only accept what `Uuid::simple` produces.
fn is_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn batch_dir(own_data: &Path, batch: &str) -> io::Result<PathBuf> {
    if !is_id(batch) {
        return Err(io::Error::other("malformed batch ID"));
    }
    let dir = root(own_data).join(batch);
    for d in [&root(own_data), &dir] {
        match fs::create_dir(d) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        if fs::info(d)?.is_reparse() {
            return Err(io::Error::other("the quarantine folder is a link"));
        }
    }
    Ok(dir)
}

#[derive(Serialize, Deserialize)]
struct Line {
    entry: QuarantineEntry,
    volume: String,
    file_id: String,
}

fn append_manifest(dir: &Path, rows: &[QuarantineRow]) -> io::Result<()> {
    let mut text = String::new();
    for r in rows {
        let line = Line { entry: r.entry.clone(), volume: r.volume.to_string(), file_id: r.file_id.to_string() };
        text += &serde_json::to_string(&line)?;
        text.push('\n');
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(MANIFEST))?;
    f.write_all(text.as_bytes())?;
    f.sync_all()
}

/// Lines cut short by a power loss are skipped; every complete line still counts.
fn read_manifest(dir: &Path) -> Vec<QuarantineRow> {
    let text = std::fs::read(dir.join(MANIFEST)).unwrap_or_default();
    let line = |l: &[u8]| {
        let l: Line = serde_json::from_slice(l).ok()?;
        Some(QuarantineRow { entry: l.entry, volume: l.volume.parse().ok()?, file_id: l.file_id.parse().ok()? })
    };
    text.split(|b| *b == b'\n').filter_map(line).collect()
}

/// Remove a batch folder that holds nothing but its manifest.
fn tidy(dir: &Path) {
    if dir::read(dir).is_ok_and(|l| l.iter().all(|e| e.name == MANIFEST)) {
        let _ = std::fs::remove_file(dir.join(MANIFEST));
        let _ = std::fs::remove_dir(dir); // only succeeds when empty
    }
}

/// Moves one group of items into quarantine. All records are safely stored before the first move.
pub(crate) struct Vault {
    dir: PathBuf,
    volume: u64,
    room: u64,
    rows: Vec<QuarantineRow>,
    moved: Vec<bool>,
}

impl Vault {
    pub fn open(x: &Executor<'_>, plan_id: &str, targets: &[Target]) -> Result<Self> {
        let dir = batch_dir(x.policy.own_data(), plan_id).map_err(os)?;
        let volume = fs::info(&dir).map_err(os)?.volume;
        let (_, held) = x.store.quarantine_totals().map_err(db)?;
        let created = now_ms();
        let rows: Vec<_> = targets
            .iter()
            .map(|t| QuarantineRow {
                entry: QuarantineEntry {
                    id: uuid::Uuid::new_v4().simple().to_string(),
                    batch_id: plan_id.into(),
                    original_path: t.path.to_string_lossy().into_owned(),
                    bytes: t.tree.map_or(t.identity.size, |f| f.bytes),
                    is_dir: t.tree.is_some(),
                    reason: t.reason.to_string(),
                    created_ms: created,
                    expires_ms: created + i64::from(x.settings.quarantine_days) * 86_400_000,
                    state: QuarantineState::Pending,
                },
                volume: t.identity.volume,
                file_id: t.identity.file_id,
            })
            .collect();
        append_manifest(&dir, &rows).map_err(os)?;
        x.store.add_quarantine(&rows).map_err(db)?;
        let room = (u64::from(x.settings.quarantine_cap_mb) << 20).saturating_sub(held);
        Ok(Self { dir, volume, room, moved: vec![false; rows.len()], rows })
    }

    /// Move the already verified object behind `handle` into place `n`.
    pub fn take(&mut self, n: usize, handle: &std::os::windows::io::OwnedHandle, volume: u64, bytes: u64) -> Result<(), Outcome> {
        if bytes > self.room {
            return skip("Quarantine is full. Restore or delete items there, or raise its limit in Settings");
        }
        if volume != self.volume {
            return skip("On a different drive than the quarantine");
        }
        fs::rename_by_handle(handle, &self.dir.join(&self.rows[n].entry.id)).map_err(|e| explain(&e))?;
        self.moved[n] = true;
        self.room -= bytes;
        Ok(())
    }

    pub fn settle(self, store: &Store) -> cleanzo_persistence::Result<()> {
        let done: Vec<_> = self.rows.into_iter().map(|r| r.entry.id).zip(self.moved).collect();
        store.settle_quarantine(&done)?;
        tidy(&self.dir);
        Ok(())
    }
}

fn payload(policy: &Policy, e: &QuarantineEntry) -> Result<PathBuf> {
    if !is_id(&e.id) || !is_id(&e.batch_id) {
        return Err(AppError::Refused("The quarantine record is malformed.".into()));
    }
    Ok(root(policy.own_data()).join(&e.batch_id).join(&e.id))
}

fn text(o: Outcome) -> AppError {
    match o {
        Outcome::Skipped(s) => AppError::Refused(s),
        Outcome::Failed(s) => AppError::Internal(s),
        Outcome::Done(_) => AppError::Internal("unexpected state".into()),
    }
}

fn os(e: io::Error) -> AppError {
    text(explain(&e))
}

fn db(e: cleanzo_persistence::StoreError) -> AppError {
    AppError::Internal(e.to_string())
}

fn held(store: &Store, id: &str) -> Result<QuarantineRow> {
    let row = store.quarantine_by_id(id).map_err(db)?.ok_or_else(|| AppError::NotFound("this quarantine item".into()))?;
    if row.entry.state != QuarantineState::Held {
        return Err(AppError::Refused("This item is no longer in quarantine.".into()));
    }
    Ok(row)
}

/// Move an entry back to exactly where it came from. Never overwrites.
pub fn restore(policy: &Policy, store: &Store, id: &str) -> Result<()> {
    let row = held(store, id)?;
    let from = payload(policy, &row.entry)?;
    let to = PathBuf::from(&row.entry.original_path);
    // A user exclusion means "do not clean here". It must not block getting a file back.
    let policy = policy.clone().with_exclusions(vec![]);
    policy.check_restore(&to).map_err(|d| AppError::Refused(format!("Cannot restore there: {}.", d.0)))?;
    let mut from_chain = ChainLock::default();
    from_chain.pin(from.parent().unwrap_or(&from)).map_err(os)?;
    let handle = if row.entry.is_dir { fs::open_dir_delete(&from) } else { fs::open_exclusive_delete(&from) }.map_err(os)?;
    let info = fs::query(&handle).map_err(os)?;
    if (info.volume, info.file_id) != (row.volume, row.file_id) {
        return Err(AppError::Refused("The stored item is not the one that was quarantined.".into()));
    }
    let mut to_chain = ChainLock::default();
    recreate_parents(&policy, &mut to_chain, to.parent().unwrap_or(&to))?;
    fs::rename_by_handle(&handle, &to).map_err(os)?;
    store.set_quarantine_state(id, QuarantineState::Restored).map_err(db)?;
    drop((handle, from_chain));
    tidy(from.parent().unwrap_or(&from));
    Ok(())
}

/// Recreate missing parents one level at a time while everything above stays pinned.
fn recreate_parents(policy: &Policy, chain: &mut ChainLock, dir: &Path) -> Result<()> {
    let mut missing = vec![];
    let mut at = dir;
    while fs::info(at).is_err() {
        missing.push(at.to_path_buf());
        at = at.parent().ok_or_else(|| AppError::Refused("The original drive is not available.".into()))?;
    }
    let f = policy.folders();
    if !missing.is_empty() && ![&f.local, &f.local_low, &f.roaming].iter().any(|r| cleanzo_platform::path::is_within(at, r)) {
        return Err(AppError::Refused("The original folder no longer exists.".into()));
    }
    chain.pin(at).map_err(os)?;
    for d in missing.iter().rev() {
        fs::create_dir(d).map_err(os)?;
        chain.pin(d).map_err(os)?;
    }
    Ok(())
}

/// Permanently delete one held entry.
pub fn purge(policy: &Policy, store: &Store, id: &str) -> Result<u64> {
    let row = store.quarantine_by_id(id).map_err(db)?.ok_or_else(|| AppError::NotFound("this quarantine item".into()))?;
    let path = payload(policy, &row.entry)?;
    let gone = fs::info(&path).is_err_and(|e| matches!(e.raw_os_error(), Some(2 | 3)));
    if gone && matches!(row.entry.state, QuarantineState::Missing | QuarantineState::Held) {
        // Nothing is left to delete. This only takes the line off the list.
        store.set_quarantine_state(id, QuarantineState::Purged).map_err(db)?;
        return Ok(0);
    }
    held(store, id)?;
    let base = root(policy.own_data());
    if !is_below(&path, &base) {
        return Err(AppError::Refused("The item is outside the quarantine.".into()));
    }
    let info = fs::info(&path).map_err(os)?;
    if (info.volume, info.file_id) != (row.volume, row.file_id) {
        return Err(AppError::Refused("The stored item is not the one that was quarantined.".into()));
    }
    purge_tree(&path).map_err(os)?;
    store.set_quarantine_state(id, QuarantineState::Purged).map_err(db)?;
    tidy(path.parent().unwrap_or(&path));
    Ok(row.entry.bytes)
}

/// Delete children first, each through its own handle, with all parents pinned. A link is
/// removed as a link; its target is never entered.
fn purge_tree(root: &Path) -> io::Result<()> {
    let mut chain = ChainLock::default();
    let mut stack = vec![(root.to_path_buf(), false)];
    while let Some((path, emptied)) = stack.pop() {
        let info = fs::info(&path)?;
        if info.is_dir() && !info.is_reparse() && !emptied {
            chain.pin(&path)?;
            stack.push((path.clone(), true));
            for e in dir::read(&path)? {
                stack.push((path.join(&e.name), false));
            }
            continue;
        }
        chain.pin(path.parent().unwrap_or(&path))?;
        let h = fs::open_exclusive_delete(&path)?;
        if key(&fs::final_path(&h)?) != key(&path) {
            return Err(io::Error::other("an item moved while it was being deleted"));
        }
        fs::purge_by_handle(&h)?;
    }
    Ok(())
}

/// Settle records left open by a crash or power loss. Never deletes and never resumes a cleanup.
pub fn reconcile(policy: &Policy, store: &Store) -> Result<u64> {
    let mut fixed = 0;
    for row in store.quarantine(QuarantineState::Pending).map_err(db)? {
        let at = fs::info(&payload(policy, &row.entry)?);
        let state = if at.is_ok_and(|i| i.file_id == row.file_id) {
            QuarantineState::Held
        } else if fs::info(Path::new(&row.entry.original_path)).is_ok() {
            store.drop_quarantine(&row.entry.id).map_err(db)?;
            fixed += 1;
            continue;
        } else {
            QuarantineState::Missing
        };
        store.set_quarantine_state(&row.entry.id, state).map_err(db)?;
        fixed += 1;
    }
    for row in store.quarantine(QuarantineState::Missing).map_err(db)? {
        if fs::info(&payload(policy, &row.entry)?).is_ok_and(|i| i.file_id == row.file_id) {
            store.set_quarantine_state(&row.entry.id, QuarantineState::Held).map_err(db)?;
            fixed += 1;
        }
    }
    fixed += adopt(policy, store)?;
    let open = store.unfinished().map_err(db)?;
    let results: Vec<_> = open
        .into_iter()
        .map(|(id, path)| {
            fixed += 1;
            if fs::info(Path::new(&path)).is_ok() {
                (id, "interrupted", "still in place".to_owned())
            } else {
                (id, "interrupted", "no longer in place".to_owned())
            }
        })
        .collect();
    store.journal_result(&results).map_err(db)?;
    Ok(fixed)
}

/// Take back stored items the database does not know, using their batch manifest.
fn adopt(policy: &Policy, store: &Store) -> Result<u64> {
    let mut found = 0;
    let base = root(policy.own_data());
    let known = store.quarantine_ids().map_err(db)?;
    for batch in dir::read(&base).unwrap_or_default() {
        let name = batch.name.to_string_lossy();
        if !batch.is_dir() || batch.is_reparse() || !is_id(&name) {
            continue;
        }
        let dir = base.join(&*name);
        let mut unknown = vec![];
        for e in dir::read(&dir).unwrap_or_default() {
            let id = e.name.to_string_lossy().into_owned();
            if is_id(&id) && !e.is_reparse() && !known.contains(&id) {
                unknown.push((id, e.file_id));
            }
        }
        if unknown.is_empty() {
            continue;
        }
        let mut rows = read_manifest(&dir);
        rows.retain(|r| r.entry.batch_id == name && unknown.contains(&(r.entry.id.clone(), r.file_id)));
        rows.iter_mut().for_each(|r| r.entry.state = QuarantineState::Held);
        store.add_quarantine(&rows).map_err(db)?;
        found += rows.len() as u64;
    }
    Ok(found)
}
