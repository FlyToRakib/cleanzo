//! Quarantine storage: `<own data>\quarantine\<batch>\<entry>`.

use crate::explain;
use cleanzo_domain::*;
use cleanzo_persistence::{QuarantineRow, Store};
use cleanzo_platform::chain::ChainLock;
use cleanzo_platform::path::{is_below, key};
use cleanzo_platform::{dir, fs};
use cleanzo_safety::Policy;
use std::io;
use std::path::{Path, PathBuf};

use crate::Outcome;

fn root(own_data: &Path) -> PathBuf {
    own_data.join("quarantine")
}

/// IDs become folder names, so only accept what `Uuid::simple` produces.
fn is_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn batch_dir(own_data: &Path, batch: &str) -> io::Result<PathBuf> {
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
    let _ = std::fs::remove_dir(from.parent().unwrap_or(&from)); // only succeeds when empty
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
    let row = held(store, id)?;
    let path = payload(policy, &row.entry)?;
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
    let _ = std::fs::remove_dir(path.parent().unwrap_or(&path)); // only succeeds when empty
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
