//! Orchestration: jobs, scan sessions, sealed plans and history. The desktop app is a thin
//! layer over this crate, so tests drive exactly what the app runs.

mod jobs;
mod plans;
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
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use jobs::Jobs;
use plans::Plan;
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
    disabled: Option<String>,
    catalog: Catalog,
    jobs: Jobs,
    sessions: Mutex<HashMap<ScanKind, Arc<Session>>>,
    plans: Mutex<HashMap<String, Plan>>,
    reports: Mutex<HashMap<String, CleanupReport>>,
    /// Folders the user chose through the native picker, by opaque ID.
    roots: Mutex<HashMap<String, PathBuf>>,
    bin_ticket: Mutex<Option<(String, i64)>>,
}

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
        let (store, mut disabled) = match Store::open(&data_dir.join("cleanzo.db")) {
            Ok(s) => (s, None),
            // The damaged file is left alone: it may hold quarantine records worth recovering.
            Err(e) => {
                (Store::in_memory().map_err(db)?, Some(format!("Cleaning is off because the safety journal could not be opened: {e}.")))
            }
        };
        let catalog = cleanzo_rules::builtin().map_err(|e| AppError::Internal(e.to_string()))?;
        let engine = Self {
            folders: c.folders,
            data_dir,
            confine: c.confine,
            store,
            disabled: None,
            catalog,
            jobs: Jobs::new(c.sink),
            sessions: Mutex::default(),
            plans: Mutex::default(),
            reports: Mutex::default(),
            roots: Mutex::default(),
            bin_ticket: Mutex::default(),
        };
        if disabled.is_none() {
            let started = engine.policy().and_then(|p| quarantine::reconcile(&p, &engine.store)).and_then(|_| {
                let s = engine.settings()?;
                engine.store.trim(now_ms() - i64::from(s.history_days) * 86_400_000).map_err(db)
            });
            disabled = started.err().map(|e| format!("Cleaning is off because the last session could not be checked: {e}."));
        }
        Ok(Arc::new(Self { disabled, ..engine }))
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
        self.disabled.as_ref().map_or(Ok(()), refused)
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
            mutation_disabled: self.disabled.clone(),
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
            let session = me.scan(kind, &roots, job, started)?;
            let id = session.id().to_owned();
            me.sessions.lock().insert(kind, Arc::new(session));
            Ok(Some(id))
        })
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
            ScanKind::Analysis => Session::analysis(analysis::analyze(&roots[0], job).map_err(read)?, started),
            ScanKind::Duplicates => Session::duplicates(cleanzo_duplicates::find(roots, &policy, job).map_err(read)?, job),
        })
    }

    pub fn cancel(&self, job_id: &str) {
        self.jobs.cancel(job_id);
    }

    pub fn job(&self, job_id: &str) -> Option<JobProgress> {
        self.jobs.status(job_id)
    }

    fn session(&self, scan_id: &str) -> Result<Arc<Session>> {
        let found = self.sessions.lock().values().find(|s| s.id() == scan_id).cloned();
        found.ok_or_else(|| AppError::NotFound("this scan. Scan again".into()))
    }

    pub fn scan_summary(&self, scan_id: &str) -> Result<ScanSummary> {
        self.session(scan_id)?.summary().cloned().ok_or_else(|| AppError::NotFound("a summary for this scan".into()))
    }

    pub fn candidate_items(&self, scan_id: &str, group_id: &str, offset: u32, limit: u32) -> Result<CandidatePage> {
        self.session(scan_id)?.items(group_id, offset as usize, limit.min(500) as usize)
    }

    pub fn analysis_summary(&self, scan_id: &str) -> Result<AnalysisSummary> {
        self.session(scan_id)?.analysis_summary()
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
        let plan = Plan::build(&*self.session(&req.scan_id)?, req, &self.policy()?)?;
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
                return refused("This plan has expired. Scan again.");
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
        let report = exec.run(&plan.preview.plan_id, plan.preview.action, plan.targets)?;
        // These items are gone or changed; the old results must not be offered again.
        self.sessions.lock().remove(&plan.kind);
        self.store
            .add_history(&HistoryEntry {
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
            })
            .map_err(db)?;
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
        *self.bin_ticket.lock() = Some((ticket.clone(), now_ms() + 120_000));
        Ok((RecycleBinInfo { items, bytes }, ticket))
    }

    pub fn empty_bin(&self, ticket: &str) -> Result<()> {
        self.can_mutate()?;
        if self.confine.is_some() {
            return refused("The real Recycle Bin is off limits in the test sandbox.");
        }
        match self.bin_ticket.lock().take() {
            Some((t, until)) if t == ticket && now_ms() <= until => {}
            _ => return refused("Please confirm again."),
        }
        let (items, bytes) = recycle::info().map_err(|e| AppError::Internal(e.to_string()))?;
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
        self.jobs.exclusive(|| each(ids, |id| quarantine::restore(&policy, &self.store, id)))
    }

    pub fn purge(&self, ids: &[String]) -> Result<Vec<SkipReason>> {
        self.can_mutate()?;
        let policy = self.policy()?;
        self.jobs.exclusive(|| each(ids, |id| quarantine::purge(&policy, &self.store, id).map(|_| ())))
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
        Ok(s)
    }

    pub fn exclusions(&self) -> Result<Vec<Exclusion>> {
        self.store.exclusions().map_err(db)
    }

    /// `path` comes from the native picker, not from the web view.
    pub fn add_exclusion(&self, path: &Path) -> Result<()> {
        let real = fs::canonical_dir(path).unwrap_or_else(|_| path.to_path_buf());
        validate(&real).map_err(|e| AppError::Refused(format!("That folder cannot be used: {e}.")))?;
        self.store.add_exclusion(&real.to_string_lossy()).map_err(db)
    }

    pub fn remove_exclusion(&self, id: i64) -> Result<()> {
        self.store.remove_exclusion(id).map_err(db)
    }

    pub fn store(&self) -> &Store {
        &self.store
    }
}

fn each(ids: &[String], act: impl Fn(&str) -> Result<()>) -> Vec<SkipReason> {
    ids.iter().filter_map(|id| act(id).err().map(|e| SkipReason { reason: e.to_string(), count: 1, example: id.clone() })).collect()
}
