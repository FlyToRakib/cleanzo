//! Local SQLite store: settings, exclusions, history, app inventory, operation journal and
//! quarantine records. File contents are never stored.

use cleanzo_domain::*;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("the database failed its integrity check")]
    Corrupt,
    #[error("the database was made by a newer version of Cleanzo")]
    Newer,
    #[error("could not read stored settings")]
    Json(#[from] serde_json::Error),
}

impl StoreError {
    /// The file itself is damaged. A locked file or a full disk does not count.
    pub fn is_damage(&self) -> bool {
        use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
        match self {
            Self::Corrupt => true,
            Self::Sql(e) => matches!(e.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase)),
            _ => false,
        }
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

const MIGRATIONS: &[&str] = &["
CREATE TABLE settings (id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT NOT NULL);
CREATE TABLE exclusions (id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE COLLATE NOCASE);
CREATE TABLE history (
  id INTEGER PRIMARY KEY, at_ms INTEGER NOT NULL, title TEXT NOT NULL, detail TEXT NOT NULL,
  removed_count INTEGER NOT NULL, removed_bytes INTEGER NOT NULL, skipped_count INTEGER NOT NULL, free_delta INTEGER NOT NULL);
CREATE TABLE app_observations (
  app_key TEXT PRIMARY KEY, name TEXT NOT NULL, publisher TEXT NOT NULL, first_ms INTEGER NOT NULL, last_ms INTEGER NOT NULL);
CREATE TABLE operation_journal (
  id INTEGER PRIMARY KEY, plan_id TEXT NOT NULL, path TEXT NOT NULL, action TEXT NOT NULL,
  state TEXT NOT NULL, note TEXT NOT NULL DEFAULT '', at_ms INTEGER NOT NULL);
CREATE INDEX journal_state ON operation_journal (state);
CREATE TABLE quarantine_entries (
  id TEXT PRIMARY KEY, batch_id TEXT NOT NULL, original_path TEXT NOT NULL, bytes INTEGER NOT NULL, is_dir INTEGER NOT NULL,
  reason TEXT NOT NULL, created_ms INTEGER NOT NULL, expires_ms INTEGER NOT NULL, state TEXT NOT NULL,
  volume TEXT NOT NULL, file_id TEXT NOT NULL);
CREATE INDEX quarantine_state ON quarantine_entries (state);
"];

pub struct Store(Mutex<Connection>);

#[derive(Debug, Clone)]
pub struct QuarantineRow {
    pub entry: QuarantineEntry,
    pub volume: u64,
    pub file_id: u128,
}

fn state_text(s: QuarantineState) -> &'static str {
    match s {
        QuarantineState::Pending => "pending",
        QuarantineState::Held => "held",
        QuarantineState::Restored => "restored",
        QuarantineState::Purged => "purged",
        QuarantineState::Missing => "missing",
    }
}

fn parse_state(s: &str) -> QuarantineState {
    match s {
        "held" => QuarantineState::Held,
        "restored" => QuarantineState::Restored,
        "purged" => QuarantineState::Purged,
        "pending" => QuarantineState::Pending,
        _ => QuarantineState::Missing,
    }
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    /// Continue with another database, after the first one could not be opened.
    pub fn replace_with(&self, other: Self) {
        *self.db() = other.0.into_inner().unwrap_or_else(|e| e.into_inner());
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut c: Connection) -> Result<Self> {
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        // FULL: a journalled intent must survive power loss before the disk is touched.
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA cache_size=-2048; PRAGMA foreign_keys=ON;")?;
        let ok: String = c.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        if ok != "ok" {
            return Err(StoreError::Corrupt);
        }
        let version = c.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))? as usize;
        if version > MIGRATIONS.len() {
            return Err(StoreError::Newer);
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = c.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", (i + 1) as u32)?;
            tx.commit()?;
        }
        Ok(Self(Mutex::new(c)))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn settings(&self) -> Result<Settings> {
        let json: Option<String> = self.db().query_row("SELECT json FROM settings WHERE id = 1", [], |r| r.get(0)).optional()?;
        // Defaults are the safe values, so unreadable settings must not switch cleaning off.
        Ok(json.and_then(|j| serde_json::from_str::<Settings>(&j).ok()).unwrap_or_default().clamped())
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        let json = serde_json::to_string(s)?;
        self.db().execute("INSERT INTO settings VALUES (1, ?1) ON CONFLICT (id) DO UPDATE SET json = ?1", [json])?;
        Ok(())
    }

    pub fn exclusions(&self) -> Result<Vec<Exclusion>> {
        let db = self.db();
        let mut q = db.prepare("SELECT id, path FROM exclusions ORDER BY path")?;
        let rows = q.query_map([], |r| Ok(Exclusion { id: r.get(0)?, path: r.get(1)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn add_exclusion(&self, path: &str) -> Result<()> {
        self.db().execute("INSERT OR IGNORE INTO exclusions (path) VALUES (?1)", [path])?;
        Ok(())
    }

    pub fn remove_exclusion(&self, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM exclusions WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn add_history(&self, h: &HistoryEntry) -> Result<()> {
        self.db().execute(
            "INSERT INTO history (at_ms, title, detail, removed_count, removed_bytes, skipped_count, free_delta) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![h.at_ms, h.title, h.detail, h.removed_count as i64, h.removed_bytes as i64, h.skipped_count as i64, h.free_delta],
        )?;
        Ok(())
    }

    pub fn history(&self, limit: u32) -> Result<Vec<HistoryEntry>> {
        let db = self.db();
        let mut q = db.prepare("SELECT id, at_ms, title, detail, removed_count, removed_bytes, skipped_count, free_delta FROM history ORDER BY id DESC LIMIT ?1")?;
        let rows = q.query_map([limit], |r| {
            Ok(HistoryEntry {
                id: r.get(0)?,
                at_ms: r.get(1)?,
                title: r.get(2)?,
                detail: r.get(3)?,
                removed_count: r.get::<_, i64>(4)? as u64,
                removed_bytes: r.get::<_, i64>(5)? as u64,
                skipped_count: r.get::<_, i64>(6)? as u64,
                free_delta: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Clears activity and finished journal lines. Quarantine records are recovery data and stay.
    pub fn clear_history(&self) -> Result<()> {
        // Overwrite the freed pages, so cleared file names are really gone from the file.
        self.db().execute_batch(
            "PRAGMA secure_delete=ON; DELETE FROM history; DELETE FROM operation_journal WHERE state <> 'intent';
             PRAGMA secure_delete=OFF; PRAGMA wal_checkpoint(TRUNCATE);",
        )?;
        Ok(())
    }

    pub fn trim(&self, before_ms: i64) -> Result<()> {
        let db = self.db();
        db.execute("DELETE FROM history WHERE at_ms < ?1", [before_ms])?;
        db.execute("DELETE FROM operation_journal WHERE at_ms < ?1 AND state <> 'intent'", [before_ms])?;
        db.execute("DELETE FROM quarantine_entries WHERE created_ms < ?1 AND state IN ('restored','purged','missing')", [before_ms])?;
        Ok(())
    }

    /// Durably record what is about to happen. Must succeed before any disk change.
    pub fn journal_intent(&self, plan_id: &str, action: &str, paths: &[String]) -> Result<Vec<i64>> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let mut ids = Vec::with_capacity(paths.len());
        {
            let mut q =
                tx.prepare_cached("INSERT INTO operation_journal (plan_id, path, action, state, at_ms) VALUES (?1,?2,?3,'intent',?4)")?;
            for p in paths {
                q.execute(params![plan_id, p, action, now_ms()])?;
                ids.push(tx.last_insert_rowid());
            }
        }
        tx.commit()?;
        Ok(ids)
    }

    /// Record results as (journal ID, state, note).
    pub fn journal_result(&self, results: &[(i64, &str, String)]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        {
            let mut q = tx.prepare_cached("UPDATE operation_journal SET state = ?2, note = ?3 WHERE id = ?1")?;
            for (id, state, note) in results {
                q.execute(params![id, state, note])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Operations with an intent but no result: the app stopped in the middle.
    pub fn unfinished(&self) -> Result<Vec<(i64, String)>> {
        let db = self.db();
        let mut q = db.prepare("SELECT id, path FROM operation_journal WHERE state = 'intent'")?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn journal_count(&self, state: &str) -> Result<u64> {
        Ok(self.db().query_row("SELECT count(*) FROM operation_journal WHERE state = ?1", [state], |r| r.get::<_, i64>(0))? as u64)
    }

    pub fn add_quarantine(&self, rows: &[QuarantineRow]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        {
            let mut q = tx.prepare_cached("INSERT INTO quarantine_entries VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)")?;
            for r in rows {
                let e = &r.entry;
                q.execute(params![
                    e.id,
                    e.batch_id,
                    e.original_path,
                    e.bytes as i64,
                    e.is_dir,
                    e.reason,
                    e.created_ms,
                    e.expires_ms,
                    state_text(e.state),
                    r.volume.to_string(),
                    r.file_id.to_string()
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_quarantine_state(&self, id: &str, state: QuarantineState) -> Result<()> {
        self.db().execute("UPDATE quarantine_entries SET state = ?2 WHERE id = ?1", [id, state_text(state)])?;
        Ok(())
    }

    /// Forget an entry whose move never happened.
    pub fn drop_quarantine(&self, id: &str) -> Result<()> {
        self.settle_quarantine(&[(id.to_owned(), false)])
    }

    /// Record which pending moves happened. The others are forgotten.
    pub fn settle_quarantine(&self, moved: &[(String, bool)]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for (id, done) in moved {
            let sql = if *done {
                "UPDATE quarantine_entries SET state = 'held' WHERE id = ?1 AND state = 'pending'"
            } else {
                "DELETE FROM quarantine_entries WHERE id = ?1 AND state = 'pending'"
            };
            tx.prepare_cached(sql)?.execute([id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn quarantine(&self, state: QuarantineState) -> Result<Vec<QuarantineRow>> {
        let db = self.db();
        let mut q = db.prepare("SELECT * FROM quarantine_entries WHERE state = ?1 ORDER BY created_ms DESC, original_path")?;
        let rows = q.query_map([state_text(state)], quarantine_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn quarantine_by_id(&self, id: &str) -> Result<Option<QuarantineRow>> {
        Ok(self.db().query_row("SELECT * FROM quarantine_entries WHERE id = ?1", [id], quarantine_row).optional()?)
    }

    /// Every entry on record, whatever its state.
    pub fn quarantine_ids(&self) -> Result<std::collections::HashSet<String>> {
        let db = self.db();
        let mut q = db.prepare("SELECT id FROM quarantine_entries")?;
        let rows = q.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// (count, bytes) currently held.
    pub fn quarantine_totals(&self) -> Result<(u64, u64)> {
        Ok(self.db().query_row("SELECT count(*), coalesce(sum(bytes), 0) FROM quarantine_entries WHERE state = 'held'", [], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64))
        })?)
    }

    /// Remember installed apps so a later absence is real evidence. Takes (key, name, publisher).
    pub fn observe_apps(&self, apps: &[(String, String, String)]) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        {
            let mut q = tx.prepare_cached(
                "INSERT INTO app_observations VALUES (?1,?2,?3,?4,?4) ON CONFLICT (app_key) DO UPDATE SET name = ?2, publisher = ?3, last_ms = ?4",
            )?;
            for (key, name, publisher) in apps {
                q.execute(params![key, name, publisher, now_ms()])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Every app ever seen installed: (key, name, publisher, last seen).
    pub fn observed_apps(&self) -> Result<Vec<(String, String, String, i64)>> {
        let db = self.db();
        let mut q = db.prepare("SELECT app_key, name, publisher, last_ms FROM app_observations")?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn quarantine_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<QuarantineRow> {
    let number = |i: usize| -> rusqlite::Result<u128> { r.get::<_, String>(i)?.parse().map_err(|_| rusqlite::Error::InvalidQuery) };
    Ok(QuarantineRow {
        entry: QuarantineEntry {
            id: r.get(0)?,
            batch_id: r.get(1)?,
            original_path: r.get(2)?,
            bytes: r.get::<_, i64>(3)? as u64,
            is_dir: r.get(4)?,
            reason: r.get(5)?,
            created_ms: r.get(6)?,
            expires_ms: r.get(7)?,
            state: parse_state(&r.get::<_, String>(8)?),
        },
        volume: number(9)? as u64,
        file_id: number(10)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_survives_reopen_and_history_clear() {
        let t = tempfile::tempdir().unwrap();
        let db = t.path().join("x.db");
        {
            let s = Store::open(&db).unwrap();
            let ids = s.journal_intent("p", "delete", &["C:\\a".into(), "C:\\b".into()]).unwrap();
            s.journal_result(&[(ids[0], "done", String::new())]).unwrap();
        }
        let s = Store::open(&db).unwrap();
        s.clear_history().unwrap();
        assert_eq!(s.unfinished().unwrap().len(), 1);
        assert_eq!(s.journal_count("done").unwrap(), 0);
    }

    #[test]
    fn corrupt_database_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let db = t.path().join("x.db");
        std::fs::write(&db, vec![7u8; 8192]).unwrap();
        assert!(Store::open(&db).is_err());
    }

    #[test]
    fn unreadable_settings_fall_back_to_safe_defaults() {
        let s = Store::in_memory().unwrap();
        s.db().execute("INSERT INTO settings VALUES (1, 'nonsense')", []).unwrap();
        assert_eq!(s.settings().unwrap().temp_age_days, 7);
    }

    #[test]
    fn cleared_names_leave_no_trace_in_the_file() {
        let t = tempfile::tempdir().unwrap();
        let db = t.path().join("x.db");
        let s = Store::open(&db).unwrap();
        let ids = s.journal_intent("p", "delete", &[r"C:\secret-name.txt".into()]).unwrap();
        s.journal_result(&[(ids[0], "done", String::new())]).unwrap();
        s.clear_history().unwrap();
        drop(s);
        let has = |p: &Path| std::fs::read(p).unwrap_or_default().windows(11).any(|w| w == b"secret-name");
        assert!(!has(&db) && !has(&t.path().join("x.db-wal")));
    }

    #[test]
    fn only_real_damage_counts_as_damage() {
        let t = tempfile::tempdir().unwrap();
        let db = t.path().join("x.db");
        std::fs::write(&db, vec![7u8; 8192]).unwrap();
        assert!(Store::open(&db).err().unwrap().is_damage());
        assert!(!Store::open(t.path()).err().unwrap().is_damage());
        assert!(!StoreError::Newer.is_damage());
    }

    #[test]
    fn stored_settings_are_clamped() {
        let s = Store::in_memory().unwrap();
        s.save_settings(&Settings { temp_age_days: 0, ..Default::default() }).unwrap();
        assert_eq!(s.settings().unwrap().temp_age_days, 7);
    }
}
