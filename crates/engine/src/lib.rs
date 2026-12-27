//! Orchestration: jobs, scan sessions, sealed plans and history. The desktop app is a thin
//! layer over this crate, so tests drive exactly what the app runs.

mod jobs;
mod plans;
mod saved;
mod sessions;

use cleanzo_cleanup::quarantine;
use cleanzo_domain::*;
use cleanzo_inventory::Inventory;
use cleanzo_persistence::{Store, StoreError};
use cleanzo_platform::folders::Folders;
use cleanzo_platform::path::{is_within, validate};
use cleanzo_platform::{fs, health, recycle, shell, volumes};
use cleanzo_rules::Catalog;
use cleanzo_safety::Policy;
use cleanzo_scanner::{analysis, candidates};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use jobs::Jobs;
use plans::Plan;
use saved::{Meta, Shelf};
use sessions::Session;

pub type Sink = Box<dyn Fn(JobProgress) + Send + Sync>;

pub struct Config {
    pub folders: Folders,
    pub data_dir: PathBuf,
    /// Sandbox root. Set by every test; never set in a release build.
    pub confine: Option<PathBuf>,
    pub sink: Sink,
}

pub struct Engine {
    folders: Folders,
    data_dir: PathBuf,
    confine: Option<PathBuf>,
    store: Store,
    /// Why cleaning is switched off, when the journal cannot be trusted.
    disabled: Mutex<Option<String>>,
    shelf: Shelf,
    catalog: Catalog,
    jobs: Jobs,
    sessions: Mutex<HashMap<ScanKind, Arc<Session>>>,
    plans: Mutex<HashMap<String, Plan>>,
    reports: Mutex<HashMap<String, CleanupReport>>,
    /// Folders the user chose through the native picker, by opaque ID.
    roots: Mutex<HashMap<String, PathBuf>>,
    bin_ticket: Mutex<Option<BinTicket>>,
}

struct BinTicket {
    id: String,
    until_ms: i64,
    items: u64,
}

/// Copy of what the user configured, so a damaged database cannot lose their exclusions.
#[derive(Serialize, Deserialize)]
struct Backup {
    settings: Settings,
    exclusions: Vec<String>,
}

const DATABASE: &str = "cleanzo.db";
const BACKUP: &str = "settings-backup.json";

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn db(e: StoreError) -> AppError {
    AppError::Internal(e.to_string())
}

fn refused<T>(m: impl Into<String>) -> Result<T> {
    Err(AppError::Refused(m.into()))
}

impl Engine {
    pub fn open(c: Config) -> Result<Arc<Self>> {
        let internal = |e: std::io::Error| AppError::Internal(format!("Could not open the data folder: {e}"));
        std::fs::create_dir_all(&c.data_dir).map_err(internal)?;
        let data_dir = fs::canonical_dir(&c.data_dir).map_err(internal)?;
        let new = !data_dir.join(DATABASE).exists();
        let (store, disabled) = match Store::open(&data_dir.join(DATABASE)) {
            Ok(s) => (s, None),
            // The damaged file is left alone: it may hold quarantine records worth recovering.
            Err(e) => {
                (Store::in_memory().map_err(db)?, Some(format!("Cleaning is off because the safety journal could not be opened: {e}.")))
            }
        };
        let catalog = cleanzo_rules::builtin().map_err(|e| AppError::Internal(e.to_string()))?;
        let shelf = Shelf::new(&data_dir);
        let engine = Self {
            folders: c.folders,
            data_dir,
            confine: c.confine,
            store,
            disabled: Mutex::new(disabled),
            shelf,
            catalog,
            jobs: Jobs::new(c.sink),
            sessions: Mutex::default(),
            plans: Mutex::default(),
            reports: Mutex::default(),
            roots: Mutex::default(),
            bin_ticket: Mutex::default(),
        };
        if engine.disabled.lock().is_none() {
            if new {
                engine.restore_backup();
            }
            if let Err(e) = engine.settle() {
                *engine.disabled.lock() = Some(format!("Cleaning is off because the last session could not be checked: {e}."));
            }
        }
        Ok(Arc::new(engine))
    }

    /// Finish what an interrupted session left open. Must succeed before anything may be changed.
    fn settle(&self) -> Result<()> {
        quarantine::reconcile(&self.policy()?, &self.store)?;
        self.store.trim(now_ms() - i64::from(self.settings()?.history_days) * 86_400_000).map_err(db)?;
        self.write_backup();
        Ok(())
    }

    fn write_backup(&self) {
        let write = || -> Result<()> {
            let b = Backup { settings: self.settings()?, exclusions: self.exclusions()?.into_iter().map(|e| e.path).collect() };
            let part = self.data_dir.join("settings-backup.part");
            let text = serde_json::to_vec(&b).map_err(|e| AppError::Internal(e.to_string()))?;
            std::fs::write(&part, text)
                .and_then(|()| std::fs::rename(&part, self.data_dir.join(BACKUP)))
                .map_err(|e| AppError::Internal(e.to_string()))
        };
        if let Err(e) = write() {
            tracing::warn!(error = %e, "could not back up settings");
        }
    }

    /// False when there was no readable copy.
    fn restore_backup(&self) -> bool {
        let read = std::fs::read(self.data_dir.join(BACKUP)).ok().and_then(|b| serde_json::from_slice::<Backup>(&b).ok());
        read.is_some_and(|b| {
            self.store.save_settings(&b.settings.clamped()).is_ok() && b.exclusions.iter().all(|e| self.store.add_exclusion(e).is_ok())
        })
    }

    /// Turn cleaning back on after the safety database could not be used. A damaged file is set
    /// aside, never deleted. Settings come back from their copy, quarantined items from theirs.
    pub fn repair(&self) -> Result<String> {
        self.jobs.exclusive(|| {
            if self.disabled.lock().is_none() {
                return Ok("Cleaning is already on.".into());
            }
            let path = self.data_dir.join(DATABASE);
            let mut told = String::from("Cleaning is on again.");
            match Store::open(&path) {
                Ok(s) => self.store.replace_with(s),
                Err(e) if e.is_damage() => {
                    // The memory database stands in, so nothing holds the damaged file open.
                    let stamp = now_ms();
                    for tail in ["", "-wal", "-shm"] {
                        let from = self.data_dir.join(format!("{DATABASE}{tail}"));
                        let to = self.data_dir.join(format!("damaged-{stamp}.db{tail}"));
                        if from.exists() {
                            std::fs::rename(from, to)
                                .map_err(|e| AppError::Internal(format!("Could not set the damaged file aside: {e}")))?;
                        }
                    }
                    self.store.replace_with(Store::open(&path).map_err(db)?);
                    told += if self.restore_backup() {
                        " Your settings and excluded folders were kept."
                    } else {
                        " Your settings and excluded folders could not be recovered. Check them in Settings before you clean."
                    };
                }
                Err(StoreError::Newer) => return refused("A newer Cleanzo made this data. Install the newest version."),
                Err(e) => return refused(format!("The safety database still cannot be opened: {e}.")),
            }
            self.settle()?;
            *self.disabled.lock() = None;
            Ok(told)
        })?
    }

    /// For every change. Built from current exclusions, so a new one applies to existing plans.
    fn policy(&self) -> Result<Policy> {
        self.build_policy(self.confine.clone())
    }

    /// For looking only. Confinement limits changes, not reading.
    fn scan_policy(&self) -> Result<Policy> {
        self.build_policy(None)
    }

    fn build_policy(&self, confine: Option<PathBuf>) -> Result<Policy> {
        let ex = self.store.exclusions().map_err(db)?.into_iter().map(|e| e.path.into()).collect();
        Ok(Policy::new(self.folders.clone(), self.data_dir.clone(), ex, confine))
    }

    /// Pending Windows updates on the test machine must not decide sandbox results.
    fn conditions(&self) -> candidates::Conditions {
        candidates::Conditions::now(self.confine.is_none())
    }

    fn can_mutate(&self) -> Result<()> {
        self.disabled.lock().as_ref().map_or(Ok(()), refused)
    }

    // ---- Overview ----

    pub fn volumes(&self) -> Vec<VolumeInfo> {
        volumes::fixed()
            .into_iter()
            .map(|v| VolumeInfo {
                is_system: is_within(&self.folders.system[0], Path::new(&v.mount)),
                supports_cleanup: matches!(v.file_system.as_str(), "NTFS" | "ReFS"),
                id: v.id,
                mount: v.mount,
                label: v.label,
                file_system: v.file_system,
                total_bytes: v.total,
                free_bytes: v.free,
            })
            .collect()
    }

    pub fn dashboard(&self) -> Result<Dashboard> {
        let (quarantine_count, quarantine_bytes) = self.store.quarantine_totals().map_err(db)?;
        let sessions = self.sessions.lock();
        let last_scan = [ScanKind::Deep, ScanKind::Smart]
            .iter()
            .filter_map(|k| sessions.get(k).and_then(|s| s.summary().cloned()))
            .max_by_key(|s| s.finished_ms);
        Ok(Dashboard {
            volumes: self.volumes(),
            recycle_bin: recycle::info().ok().map(|(items, bytes)| RecycleBinInfo { items, bytes }),
            quarantine_bytes,
            quarantine_count,
            last_cleanup: self.store.history(1).map_err(db)?.pop(),
            last_scan,
            mutation_disabled: self.disabled.lock().clone(),
            app_version: env!("CARGO_PKG_VERSION").into(),
        })
    }

    pub fn disk_health(&self) -> Vec<DiskHealth> {
        health::disks()
            .into_iter()
            .map(|d| DiskHealth {
                name: d.name,
                media_type: d.media,
                bus_type: d.bus,
                size_bytes: d.size,
                health: match d.predicts_failure {
                    Some(true) => "Drive predicts a failure. Back up your files now.",
                    Some(false) => "No failure predicted",
                    None => "Not reported",
                }
                .into(),
            })
            .collect()
    }

    /// Record installed apps so a later removal is known, not guessed.
    pub fn observe_apps(&self) -> Result<()> {
        self.store.observe_apps(&Inventory::collect(&self.policy()?).observations()).map_err(db)
    }

    // ---- Scans ----

    /// Remember a folder from the native picker and hand back an opaque ID.
    pub fn register_root(&self, path: &Path) -> Result<String> {
        validate(path).map_err(|e| AppError::Refused(format!("That folder cannot be used: {e}.")))?;
        let id = new_id();
        self.roots.lock().insert(id.clone(), path.to_path_buf());
        Ok(id)
    }

    fn root(&self, id: &str) -> Result<PathBuf> {
        if let Some(p) = self.roots.lock().get(id) {
            return Ok(p.clone());
        }
        if let Some(m) = self.analysis_meta(id) {
            return Ok(m.root);
        }
        let v = self.volumes().into_iter().find(|v| v.id == id);
        v.map(|v| v.mount.into()).ok_or_else(|| AppError::NotFound("this drive or folder".into()))
    }

    /// Smart, Deep and Leftovers need no root. Analysis takes one, Duplicates one or more.
    pub fn start_scan(self: &Arc<Self>, kind: ScanKind, root_ids: &[String]) -> Result<String> {
        let roots = root_ids.iter().map(|r| self.root(r)).collect::<Result<Vec<_>>>()?;
        if matches!(kind, ScanKind::Analysis | ScanKind::Duplicates) && roots.is_empty() {
            return refused("Choose a drive or folder first.");
        }
        let me = self.clone();
        self.jobs.start(&format!("scan:{}", sessions::kind_name(kind)), move |job, _| {
            let started = std::time::Instant::now();
            let session = if kind == ScanKind::Analysis {
                match me.analyze(&roots[0], job, started)? {
                    Some(s) => s,
                    None => return Ok(None),
                }
            } else {
                me.scan(kind, &roots, job, started)?
            };
            let id = session.id().to_owned();
            me.sessions.lock().insert(kind, Arc::new(session));
            Ok(Some(id))
        })
    }

    /// `None` when the user stopped a rescan: the earlier complete result stays.
    fn analyze(&self, root: &Path, job: &JobToken, started: std::time::Instant) -> Result<Option<Session>> {
        let read = |e: std::io::Error| AppError::Internal(format!("Could not read that location: {e}"));
        let mut data = analysis::analyze(root, job).map_err(read)?;
        let mut meta = Meta::new(&data, started.elapsed().as_millis() as u64).map_err(read)?;
        let shown = self.sessions.lock().get(&ScanKind::Analysis).cloned();
        let shown = shown.filter(|s| matches!(&**s, Session::Analysis { meta: m, data } if m.same_place(&meta) && !data.cancelled));
        let saved = self.shelf.list().into_iter().map(|(m, _)| m).find(|m| m.same_place(&meta));
        if data.cancelled {
            return Ok(if shown.is_some() { None } else { Some(Session::Analysis { meta, data }) });
        }
        job.phase("Comparing with the last scan", None);
        if let Some(Session::Analysis { meta: m, data: old }) = shown.as_deref() {
            meta.previous_ms = Some(m.finished_ms);
            data.compare_with(old);
        } else if let Some((m, old)) = saved.and_then(|m| self.shelf.load(&m.id).ok()) {
            meta.previous_ms = Some(m.finished_ms);
            data.compare_with(&old);
        }
        self.keep(&mut meta, &data);
        Ok(Some(Session::Analysis { meta, data }))
    }

    /// Save a finished analysis if the user wants that. Failing to is never an error for the scan.
    fn keep(&self, meta: &mut Meta, data: &analysis::Analysis) {
        if data.cancelled || !self.settings().is_ok_and(|s| s.keep_scans) {
            return;
        }
        if let Err(e) = self.shelf.save(meta, data) {
            tracing::warn!(error = %e, "could not save the scan");
        }
    }

    fn analysis_meta(&self, id: &str) -> Option<Meta> {
        match self.sessions.lock().get(&ScanKind::Analysis).map(|s| &**s) {
            Some(Session::Analysis { meta, .. }) if meta.id == id => Some(meta.clone()),
            _ => self.shelf.find(id),
        }
    }

    pub fn saved_scans(&self) -> Vec<SavedScan> {
        let view = |(m, stored_bytes): (Meta, u64)| SavedScan {
            connected: fs::info(&m.root).is_ok_and(|i| i.volume == m.volume),
            root: m.root.to_string_lossy().into_owned(),
            id: m.id,
            finished_ms: m.finished_ms,
            bytes: m.bytes,
            files: m.files,
            stored_bytes,
        };
        self.shelf.list().into_iter().map(view).collect()
    }

    /// Show a saved scan again. Returns the scan ID to use.
    pub fn open_scan(&self, id: &str) -> Result<String> {
        if self.session(id).is_err() {
            let (meta, data) =
                self.shelf.load(id).map_err(|_| AppError::NotFound("this saved scan. It may be damaged, so scan again".into()))?;
            self.sessions.lock().insert(ScanKind::Analysis, Arc::new(Session::Analysis { meta, data }));
        }
        Ok(id.to_owned())
    }

    pub fn delete_scans(&self) -> Result<()> {
        self.sessions.lock().remove(&ScanKind::Analysis);
        self.shelf.clear();
        Ok(())
    }

    fn scan(&self, kind: ScanKind, roots: &[PathBuf], job: &JobToken, started: std::time::Instant) -> Result<Session> {
        let policy = self.scan_policy()?;
        let read = |e: std::io::Error| AppError::Internal(format!("Could not read that location: {e}"));
        Ok(match kind {
            ScanKind::Smart | ScanKind::Deep => {
                let age = self.settings()?.temp_age_days;
                Session::clean(
                    kind,
                    candidates::scan(&self.catalog, kind == ScanKind::Deep, age, &policy, &self.conditions(), job),
                    job,
                    started,
                )
            }
            ScanKind::Leftovers => {
                job.phase("Reading installed apps", None);
                let inv = Inventory::collect(&policy);
                let seen: Vec<_> = self.store.observed_apps().map_err(db)?.into_iter().map(|(k, n, p, _)| (k, n, p)).collect();
                let found = cleanzo_inventory::leftovers(&inv, &seen, &policy, job);
                self.store.observe_apps(&inv.observations()).map_err(db)?;
                Session::leftovers(found, job, started)
            }
            ScanKind::Analysis => unreachable!("handled by `analyze`"),
            ScanKind::Duplicates => Session::duplicates(cleanzo_duplicates::find(roots, &policy, job).map_err(read)?, job),
        })
    }

    pub fn cancel(&self, job_id: &str) {
        self.jobs.cancel(job_id);
    }

    pub fn running_jobs(&self) -> Vec<JobProgress> {
        self.jobs.running()
    }

    /// True while files are being changed, when closing the app should wait.
    pub fn is_changing_files(&self) -> bool {
        self.jobs.changing()
    }

    pub fn job(&self, job_id: &str) -> Option<JobProgress> {
        self.jobs.status(job_id)
    }

    fn session(&self, scan_id: &str) -> Result<Arc<Session>> {
        let found = self.sessions.lock().values().find(|s| s.id() == scan_id).cloned();
        found.ok_or_else(|| AppError::NotFound("this scan. Scan again".into()))
    }

    pub fn scan_summary(&self, scan_id: &str) -> Result<ScanSummary> {
        self.session(scan_id)?.current_summary(&self.conditions()).ok_or_else(|| AppError::NotFound("a summary for this scan".into()))
    }

    pub fn candidate_items(&self, scan_id: &str, group_id: &str, offset: u32, limit: u32) -> Result<CandidatePage> {
        self.session(scan_id)?.items(group_id, offset as usize, limit.min(500) as usize)
    }

    pub fn analysis_summary(&self, scan_id: &str) -> Result<AnalysisSummary> {
        let last = self.store.history(1).map_err(db)?.first().map_or(0, |h| h.at_ms);
        self.session(scan_id)?.analysis_summary(last)
    }

    pub fn folder(&self, scan_id: &str, folder: u32) -> Result<FolderView> {
        self.session(scan_id)?.folder(folder)
    }

    pub fn large_files(&self, q: &LargeFileQuery) -> Result<LargeFilePage> {
        self.session(&q.scan_id)?.large_files(q, &self.policy()?)
    }

    pub fn duplicates(&self, scan_id: &str, offset: u32, limit: u32) -> Result<DuplicatePage> {
        self.session(scan_id)?.duplicate_page(offset as usize, limit.min(200) as usize, &self.policy()?)
    }

    /// Show a scanned item in File Explorer. Takes IDs, never a path.
    pub fn reveal(&self, scan_id: &str, group_id: &str, item: u32) -> Result<()> {
        let path = self.session(scan_id)?.path_of(group_id, item)?;
        shell::reveal(&path).map_err(|e| AppError::Internal(format!("Could not open File Explorer: {e}")))
    }

    pub fn open_tool(&self, tool: SystemTool) -> Result<()> {
        let t = match tool {
            SystemTool::StorageSense => shell::Tool::StorageSense,
            SystemTool::OptimizeDrives => shell::Tool::OptimizeDrives,
            SystemTool::InstalledApps => shell::Tool::InstalledApps,
            SystemTool::RecycleBin => shell::Tool::RecycleBin,
        };
        shell::open_tool(t).map_err(|e| AppError::Internal(format!("Could not open it: {e}")))
    }

    // ---- Plans ----

    /// Seal the user's selection into a short-lived, single-use plan.
    pub fn create_plan(&self, req: &PlanRequest) -> Result<PlanPreview> {
        self.can_mutate()?;
        let plan = Plan::build(&*self.session(&req.scan_id)?, req, &self.policy()?, &self.conditions())?;
        let preview = plan.preview.clone();
        let mut plans = self.plans.lock();
        // Only the plan on screen can be run.
        plans.clear();
        plans.insert(preview.plan_id.clone(), plan);
        Ok(preview)
    }

    /// Run a plan the user approved. The digest proves it is the plan that was shown.
    pub fn execute_plan(self: &Arc<Self>, plan_id: &str, digest: &str) -> Result<String> {
        self.can_mutate()?;
        {
            let plans = self.plans.lock();
            let plan =
                plans.get(plan_id).ok_or_else(|| AppError::Refused("This plan was already used or replaced. Review again.".into()))?;
            if plan.preview.digest != digest {
                return refused("The approval does not match the plan.");
            }
            if now_ms() > plan.preview.expires_ms {
                return refused("This review is more than 15 minutes old. Close it and review again.");
            }
        }
        let (me, id) = (self.clone(), plan_id.to_owned());
        self.jobs.start("cleanup", move |job, job_id| {
            // Taken inside the job: it can run once at most.
            let plan = me.plans.lock().remove(&id).ok_or_else(|| AppError::Refused("This plan was already used.".into()))?;
            let report = me.run_plan(plan, job)?;
            me.reports.lock().insert(job_id.to_owned(), report);
            Ok(Some(job_id.to_owned()))
        })
    }

    fn run_plan(&self, plan: Plan, job: &JobToken) -> Result<CleanupReport> {
        let policy = self.policy()?;
        let settings = self.settings()?;
        let conditions = plan.conditions;
        let blocked_now = |group: usize| {
            conditions.get(group).and_then(
                |(closed, defer)| {
                    if closed.is_empty() && !defer { None } else { self.conditions().blocked(closed, *defer) }
                },
            )
        };
        let exec = cleanzo_cleanup::Executor { policy: &policy, store: &self.store, job, settings: &settings, blocked_now: &blocked_now };
        let ran = exec.run(&plan.preview.plan_id, plan.preview.action, plan.targets);
        // These items are gone or changed; the old results must not be offered again. Smart Clean
        // and Deep Clean list the same files.
        let used = match plan.kind {
            ScanKind::Smart | ScanKind::Deep => vec![ScanKind::Smart, ScanKind::Deep],
            k => vec![k],
        };
        let old = {
            let mut s = self.sessions.lock();
            used.iter().filter_map(|k| s.remove(k)).next_back()
        };
        if ran.is_err() {
            // Items already moved must show up in quarantine now, not after a restart.
            if let Err(e) = self.settle() {
                *self.disabled.lock() = Some(format!("Cleaning is off because the last cleanup could not be recorded: {e}."));
            }
        }
        let (mut report, removed) = ran?;
        // The files are already changed, so a problem here must not hide the report.
        let noted = self.store.add_history(&HistoryEntry {
            id: 0,
            at_ms: report.finished_ms,
            title: match report.action {
                Action::DeletePermanently => "Cleaned",
                Action::Quarantine => "Moved to quarantine",
                Action::RecycleBin => "Moved to Recycle Bin",
            }
            .into(),
            detail: plan.preview.groups.iter().map(|g| g.title.as_str()).take(4).collect::<Vec<_>>().join(", "),
            removed_count: report.removed_count,
            removed_bytes: report.removed_bytes,
            skipped_count: report.skipped_count + report.failed_count,
            free_delta: report.free_after as i64 - report.free_before as i64,
        });
        if let Err(e) = noted {
            tracing::warn!(error = %e, "could not record the cleanup in the activity list");
        }
        if let Some(mut next) = old.and_then(|s| s.without(&removed)) {
            if let Session::Analysis { meta, data } = &mut next {
                self.keep(meta, data);
            }
            report.next_scan_id = Some(next.id().to_owned());
            self.sessions.lock().insert(plan.kind, Arc::new(next));
        }
        Ok(report)
    }

    pub fn report(&self, job_id: &str) -> Result<CleanupReport> {
        self.reports.lock().get(job_id).cloned().ok_or_else(|| AppError::NotFound("this report".into()))
    }

    // ---- Recycle Bin ----

    /// First step: returns what would be lost and a ticket valid for two minutes.
    pub fn prepare_empty_bin(&self) -> Result<(RecycleBinInfo, String)> {
        let (items, bytes) = recycle::info().map_err(|e| AppError::Internal(e.to_string()))?;
        let ticket = new_id();
        *self.bin_ticket.lock() = Some(BinTicket { id: ticket.clone(), until_ms: now_ms() + 120_000, items });
        Ok((RecycleBinInfo { items, bytes }, ticket))
    }

    pub fn empty_bin(&self, ticket: &str) -> Result<()> {
        self.can_mutate()?;
        if self.confine.is_some() {
            return refused("The real Recycle Bin is off limits in the test sandbox.");
        }
        let ticket = self.bin_ticket.lock().take().filter(|t| t.id == ticket && now_ms() <= t.until_ms);
        let Some(ticket) = ticket else { return refused("Please confirm again.") };
        self.jobs.exclusive(|| self.empty_bin_now(ticket.items))?
    }

    fn empty_bin_now(&self, approved: u64) -> Result<()> {
        let (items, bytes) = recycle::info().map_err(|e| AppError::Internal(e.to_string()))?;
        if items > approved {
            return refused("More files were added to the Recycle Bin. Look at it again before you empty it.");
        }
        recycle::empty().map_err(|e| AppError::Internal(format!("Windows could not empty the Recycle Bin: {e}")))?;
        self.store
            .add_history(&HistoryEntry {
                id: 0,
                at_ms: now_ms(),
                title: "Emptied Recycle Bin".into(),
                detail: "Done by Windows".into(),
                removed_count: items,
                removed_bytes: bytes,
                skipped_count: 0,
                free_delta: bytes as i64,
            })
            .map_err(db)
    }

    // ---- Quarantine, history, settings ----

    pub fn quarantine(&self) -> Result<Vec<QuarantineEntry>> {
        let mut rows = self.store.quarantine(QuarantineState::Held).map_err(db)?;
        rows.extend(self.store.quarantine(QuarantineState::Missing).map_err(db)?);
        Ok(rows.into_iter().map(|r| r.entry).collect())
    }

    /// Restore each ID and return the ones that failed, with the reason.
    pub fn restore(&self, ids: &[String]) -> Result<Vec<SkipReason>> {
        self.can_mutate()?;
        let policy = self.policy()?;
        self.quarantine_change("Restored from quarantine", ids, |id| quarantine::restore(&policy, &self.store, id))
    }

    pub fn purge(&self, ids: &[String]) -> Result<Vec<SkipReason>> {
        self.can_mutate()?;
        let policy = self.policy()?;
        self.quarantine_change("Deleted from quarantine", ids, |id| quarantine::purge(&policy, &self.store, id).map(|_| ()))
    }

    /// Change each entry, record the result as one activity line and return what failed.
    fn quarantine_change(&self, title: &str, ids: &[String], act: impl Fn(&str) -> Result<()>) -> Result<Vec<SkipReason>> {
        self.jobs.exclusive(|| {
            let (mut done, mut bytes, mut names, mut failed) = (0, 0, vec![], vec![]);
            for id in ids {
                let entry = self.store.quarantine_by_id(id).ok().flatten().map(|r| r.entry);
                match act(id) {
                    Ok(()) => {
                        done += 1;
                        if let Some(e) = entry {
                            bytes += e.bytes;
                            if names.len() < 4 && !names.contains(&e.reason) {
                                names.push(e.reason);
                            }
                        }
                    }
                    Err(e) => {
                        failed.push(SkipReason {
                            reason: e.to_string(),
                            count: 1,
                            example: entry.map_or_else(|| id.clone(), |e| e.original_path),
                        });
                    }
                }
            }
            if done > 0 {
                let line = HistoryEntry {
                    id: 0,
                    at_ms: now_ms(),
                    title: title.into(),
                    detail: names.join(", "),
                    removed_count: done,
                    removed_bytes: bytes,
                    skipped_count: failed.len() as u64,
                    free_delta: 0,
                };
                if let Err(e) = self.store.add_history(&line) {
                    tracing::warn!(error = %e, "could not record the change in the activity list");
                }
            }
            failed
        })
    }

    pub fn history(&self) -> Result<Vec<HistoryEntry>> {
        self.store.history(200).map_err(db)
    }

    pub fn clear_history(&self) -> Result<()> {
        self.store.clear_history().map_err(db)
    }

    pub fn settings(&self) -> Result<Settings> {
        self.store.settings().map_err(db)
    }

    pub fn save_settings(&self, s: Settings) -> Result<Settings> {
        let s = s.clamped();
        self.store.save_settings(&s).map_err(db)?;
        if !s.keep_scans {
            self.shelf.clear();
        }
        self.write_backup();
        Ok(s)
    }

    pub fn exclusions(&self) -> Result<Vec<Exclusion>> {
        self.store.exclusions().map_err(db)
    }

    /// `path` comes from the native picker, not from the web view.
    pub fn add_exclusion(&self, path: &Path) -> Result<()> {
        let real = fs::canonical_dir(path).unwrap_or_else(|_| path.to_path_buf());
        validate(&real).map_err(|e| AppError::Refused(format!("That folder cannot be used: {e}.")))?;
        self.store.add_exclusion(&real.to_string_lossy()).map_err(db)?;
        self.write_backup();
        Ok(())
    }

    pub fn remove_exclusion(&self, id: i64) -> Result<()> {
        self.store.remove_exclusion(id).map_err(db)?;
        self.write_backup();
        Ok(())
    }

    pub fn store(&self) -> &Store {
        &self.store
    }
}
