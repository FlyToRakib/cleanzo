//! Shared data types. Everything here is plain data: no I/O and no policy.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

macro_rules! dto {
    ($($(#[$m:meta])* pub struct $name:ident { $($body:tt)* })*) => {$(
        #[derive(Debug, Clone, Serialize, Deserialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        $(#[$m])*
        pub struct $name { $($body)* }
    )*};
}

macro_rules! dto_enum {
    ($($(#[$m:meta])* pub enum $name:ident { $($body:tt)* })*) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
        #[serde(rename_all = "camelCase")]
        #[ts(export)]
        pub enum $name { $($body)* }
    )*};
}

/// Stable identity of a file as observed under a handle or directory listing.
/// Backend only: it is never sent to the UI and never accepted from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileIdentity {
    pub volume: u64,
    pub file_id: u128,
    pub size: u64,
    /// FILETIME ticks (100 ns since 1601).
    pub modified: i64,
}

dto_enum! {
    /// How much care a candidate needs. Blocked items carry a reason instead of an action.
    pub enum Risk { Safe, Recommended, Advanced }

    pub enum Action { DeletePermanently, Quarantine, RecycleBin }

    pub enum ScanKind { Smart, Deep, Leftovers, Analysis, Duplicates }

    pub enum Confidence { High, Medium, Low }

    pub enum JobState { Running, Completed, Cancelled, Failed }

    pub enum QuarantineState { Pending, Held, Restored, Purged, Missing }

    pub enum Theme { System, Light, Dark }

    pub enum SystemTool { StorageSense, OptimizeDrives, InstalledApps, RecycleBin }

    pub enum SortKey { Size, Name, Modified }
}

dto! {
    pub struct VolumeInfo {
        /// Stable volume GUID path, not the drive letter.
        pub id: String,
        pub mount: String,
        pub label: String,
        pub file_system: String,
        pub total_bytes: u64,
        pub free_bytes: u64,
        pub is_system: bool,
        pub supports_cleanup: bool,
    }

    pub struct DiskHealth {
        pub name: String,
        pub media_type: String,
        pub bus_type: String,
        pub size_bytes: u64,
        /// Exactly what Windows reports, or "Not reported".
        pub health: String,
    }

    /// One reviewable line in a cleanup scan.
    pub struct CandidateGroup {
        pub id: String,
        pub title: String,
        pub owner: String,
        pub category: String,
        pub risk: Risk,
        pub why: String,
        pub impact: String,
        pub location: String,
        pub item_count: u64,
        pub bytes: u64,
        pub preselected: bool,
        /// Set when the group is shown but cannot be cleaned now.
        pub blocked_reason: Option<String>,
        pub confidence: Option<Confidence>,
        pub evidence: Vec<String>,
    }

    pub struct CandidateItem {
        pub id: u32,
        pub path: String,
        pub bytes: u64,
        pub modified_ms: i64,
    }

    pub struct CandidatePage {
        pub total: u64,
        pub items: Vec<CandidateItem>,
    }

    pub struct ScanSummary {
        pub scan_id: String,
        pub kind: ScanKind,
        pub finished_ms: i64,
        pub elapsed_ms: u64,
        pub groups: Vec<CandidateGroup>,
        pub protected_count: u64,
        pub inaccessible_count: u64,
        pub cancelled: bool,
    }

    pub struct GroupSelection {
        pub group_id: String,
        /// `None` selects every item in the group.
        pub only: Option<Vec<u32>>,
        pub except: Vec<u32>,
    }

    pub struct PlanRequest {
        pub scan_id: String,
        pub action: Action,
        pub selections: Vec<GroupSelection>,
    }

    pub struct PlanPreview {
        pub plan_id: String,
        /// Seal over the exact items. It must be echoed back to run the plan.
        pub digest: String,
        pub action: Action,
        pub item_count: u64,
        pub bytes: u64,
        pub rejected_count: u64,
        pub expires_ms: i64,
        pub groups: Vec<PlanGroup>,
        /// The first hand-picked files by name, so personal files are never approved unseen.
        pub paths: Vec<String>,
    }

    pub struct PlanGroup {
        pub title: String,
        pub item_count: u64,
        pub bytes: u64,
    }

    pub struct SkipReason {
        pub reason: String,
        pub count: u64,
        pub example: String,
    }

    pub struct CleanupReport {
        pub action: Action,
        pub finished_ms: i64,
        pub removed_count: u64,
        pub removed_bytes: u64,
        pub skipped_count: u64,
        pub failed_count: u64,
        pub free_before: u64,
        pub free_after: u64,
        pub cancelled: bool,
        pub reasons: Vec<SkipReason>,
        /// The same scan without the removed files, when the user can carry on from it.
        pub next_scan_id: Option<String>,
    }

    pub struct JobProgress {
        pub job_id: String,
        pub kind: String,
        pub state: JobState,
        pub sequence: u64,
        pub phase: String,
        pub items: u64,
        pub bytes: u64,
        /// Only set when the total is really known.
        pub total: Option<u64>,
        pub elapsed_ms: u64,
        /// Scan ID or other result key once completed.
        pub result_id: Option<String>,
        pub error: Option<String>,
    }

    pub struct FolderNode {
        pub id: u32,
        pub name: String,
        pub bytes: u64,
        pub allocated: u64,
        pub files: u64,
        pub folders: u64,
        pub has_children: bool,
        /// Growth since the previous scan of the same place. `None` without one.
        pub change: Option<i64>,
    }

    pub struct FolderView {
        pub scan_id: String,
        pub node: FolderNode,
        pub path: String,
        pub breadcrumbs: Vec<FolderNode>,
        pub children: Vec<FolderNode>,
        /// Bytes of files directly in this folder.
        pub own_file_bytes: u64,
        pub own_file_count: u64,
    }

    pub struct TypeUsage { pub name: String, pub bytes: u64, pub files: u64 }

    pub struct AnalysisSummary {
        pub scan_id: String,
        pub root: String,
        pub bytes: u64,
        pub allocated: u64,
        pub files: u64,
        pub folders: u64,
        pub inaccessible: u64,
        pub links_skipped: u64,
        pub cloud_only: u64,
        pub hard_link_bytes: u64,
        pub elapsed_ms: u64,
        pub cancelled: bool,
        pub types: Vec<TypeUsage>,
        pub finished_ms: i64,
        /// When the scan it is compared with was made.
        pub previous_ms: Option<i64>,
        /// Files were cleaned after this scan, so sizes may be out of date.
        pub cleaned_since: bool,
    }

    /// A Storage Analyzer result kept on this PC.
    pub struct SavedScan {
        /// Scan ID once opened.
        pub id: String,
        pub root: String,
        pub finished_ms: i64,
        pub bytes: u64,
        pub files: u64,
        /// Space the saved result itself takes.
        pub stored_bytes: u64,
        /// False when that drive is not connected or a different one uses its letter.
        pub connected: bool,
    }

    pub struct LargeFileQuery {
        pub scan_id: String,
        pub min_bytes: u64,
        pub search: String,
        /// Lowercase extensions without the dot. Empty means all.
        pub extensions: Vec<String>,
        pub older_than_days: u32,
        pub sort: SortKey,
        pub offset: u32,
        pub limit: u32,
    }

    pub struct LargeFile {
        pub id: u32,
        pub name: String,
        pub folder: String,
        pub bytes: u64,
        pub modified_ms: i64,
        /// Why the file cannot be recycled from here, if it is protected.
        pub protected_reason: Option<String>,
    }

    pub struct LargeFilePage { pub total: u64, pub bytes: u64, pub items: Vec<LargeFile> }

    pub struct DuplicateMember {
        pub id: u32,
        pub path: String,
        pub modified_ms: i64,
        pub suggested_keeper: bool,
        pub protected_reason: Option<String>,
    }

    pub struct DuplicateGroup {
        pub id: String,
        pub bytes_each: u64,
        pub reclaimable: u64,
        pub members: Vec<DuplicateMember>,
    }

    pub struct DuplicatePage {
        pub scan_id: String,
        pub total_groups: u64,
        pub reclaimable: u64,
        pub cancelled: bool,
        pub groups: Vec<DuplicateGroup>,
    }

    pub struct RecycleBinInfo { pub items: u64, pub bytes: u64 }

    pub struct QuarantineEntry {
        pub id: String,
        pub batch_id: String,
        pub original_path: String,
        pub bytes: u64,
        pub is_dir: bool,
        pub reason: String,
        pub created_ms: i64,
        pub expires_ms: i64,
        pub state: QuarantineState,
    }

    pub struct HistoryEntry {
        pub id: i64,
        pub at_ms: i64,
        pub title: String,
        pub detail: String,
        pub removed_count: u64,
        pub removed_bytes: u64,
        pub skipped_count: u64,
        pub free_delta: i64,
    }

    pub struct Exclusion { pub id: i64, pub path: String }

    /// Missing values take their default, so a new setting never locks out an older database.
    #[serde(default)]
    pub struct Settings {
        pub theme: Theme,
        /// Minimum age for temporary files. Clamped to 7..=90 days.
        pub temp_age_days: u32,
        /// Clamped to 1..=90 days.
        pub quarantine_days: u32,
        /// Clamped to 256..=20480 MiB.
        pub quarantine_cap_mb: u32,
        /// Clamped to 7..=365 days.
        pub history_days: u32,
        pub keep_cache_in_quarantine: bool,
        /// Keep Storage Analyzer results between sessions.
        pub keep_scans: bool,
    }

    pub struct Dashboard {
        pub volumes: Vec<VolumeInfo>,
        pub recycle_bin: Option<RecycleBinInfo>,
        pub quarantine_bytes: u64,
        pub quarantine_count: u64,
        pub last_cleanup: Option<HistoryEntry>,
        pub last_scan: Option<ScanSummary>,
        /// Set when the journal could not be trusted; cleaning is disabled.
        pub mutation_disabled: Option<String>,
        pub app_version: String,
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            temp_age_days: 7,
            quarantine_days: 7,
            quarantine_cap_mb: 2048,
            history_days: 90,
            keep_cache_in_quarantine: false,
            keep_scans: true,
        }
    }
}

impl Settings {
    /// Force every value into its safe range, whatever the UI or database supplied.
    pub fn clamped(mut self) -> Self {
        self.temp_age_days = self.temp_age_days.clamp(7, 90);
        self.quarantine_days = self.quarantine_days.clamp(1, 90);
        self.quarantine_cap_mb = self.quarantine_cap_mb.clamp(256, 20_480);
        self.history_days = self.history_days.clamp(7, 365);
        self
    }
}

/// Shared progress counters and cancel flag for one background job.
#[derive(Debug, Default)]
pub struct JobToken {
    cancel: std::sync::atomic::AtomicBool,
    items: std::sync::atomic::AtomicU64,
    bytes: std::sync::atomic::AtomicU64,
    /// Zero means unknown.
    total: std::sync::atomic::AtomicU64,
    phase: std::sync::Mutex<String>,
}

impl JobToken {
    pub fn cancel(&self) {
        self.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn add(&self, items: u64, bytes: u64) {
        self.items.fetch_add(items, std::sync::atomic::Ordering::Relaxed);
        self.bytes.fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
    }
    /// Start a new phase and reset the counters.
    pub fn phase(&self, name: &str, total: Option<u64>) {
        *self.phase.lock().unwrap_or_else(|e| e.into_inner()) = name.to_owned();
        self.items.store(0, std::sync::atomic::Ordering::Relaxed);
        self.bytes.store(0, std::sync::atomic::Ordering::Relaxed);
        self.total.store(total.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
    }
    /// (phase, items, bytes, total)
    pub fn read(&self) -> (String, u64, u64, Option<u64>) {
        let o = std::sync::atomic::Ordering::Relaxed;
        let total = self.total.load(o);
        let phase = self.phase.lock().unwrap_or_else(|e| e.into_inner()).clone();
        (phase, self.items.load(o), self.bytes.load(o), (total > 0).then_some(total))
    }
}

const FILETIME_UNIX_EPOCH: i64 = 116_444_736_000_000_000;
pub const FILETIME_PER_DAY: i64 = 864_000_000_000;

pub fn filetime_to_ms(ft: i64) -> i64 {
    (ft - FILETIME_UNIX_EPOCH) / 10_000
}

pub fn now_filetime() -> i64 {
    now_ms() * 10_000 + FILETIME_UNIX_EPOCH
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    Refused(String),
    #[error("Not found: {0}")]
    NotFound(String),
    #[error("{0}")]
    Internal(String),
}

pub type Result<T, E = AppError> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_cannot_leave_safe_bounds() {
        let s = Settings { temp_age_days: 0, quarantine_days: 0, quarantine_cap_mb: 0, history_days: 0, ..Default::default() }.clamped();
        assert_eq!((s.temp_age_days, s.quarantine_days, s.quarantine_cap_mb, s.history_days), (7, 1, 256, 7));
    }

    #[test]
    fn settings_from_an_older_version_still_load() {
        let old =
            r#"{"theme":"dark","tempAgeDays":30,"quarantineDays":7,"quarantineCapMb":2048,"historyDays":90,"keepCacheInQuarantine":true}"#;
        let s: Settings = serde_json::from_str(old).unwrap();
        assert_eq!((s.temp_age_days, s.keep_cache_in_quarantine, s.keep_scans), (30, true, true));
    }

    #[test]
    fn filetime_round_trip() {
        let now = now_ms();
        assert!((filetime_to_ms(now_filetime()) - now).abs() < 1000);
    }
}
