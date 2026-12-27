//! Thin, typed bridge to the engine. Nothing here accepts a file path from the web view.

use cleanzo_domain::*;
use cleanzo_engine::Engine;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

type E<'a> = State<'a, Arc<Engine>>;
type R<T> = std::result::Result<T, String>;

fn out<T>(r: Result<T>) -> R<T> {
    r.map_err(|e| e.to_string())
}

macro_rules! commands {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty = |$e:ident| $body:expr;)*) => {$(
        #[tauri::command(async)]
        fn $name(engine: E<'_>, $($arg: $ty),*) -> R<$ret> {
            let $e: &Arc<Engine> = &engine;
            out($body)
        }
    )*};
}

commands! {
    get_dashboard() -> Dashboard = |e| e.dashboard();
    get_disk_health() -> Vec<DiskHealth> = |e| Ok(e.disk_health());
    start_scan(kind: ScanKind, roots: Vec<String>) -> String = |e| e.start_scan(kind, &roots);
    cancel_job(job_id: String) -> () = |e| { e.cancel(&job_id); Ok(()) };
    get_job(job_id: String) -> Option<JobProgress> = |e| Ok(e.job(&job_id));
    get_scan_summary(scan_id: String) -> ScanSummary = |e| e.scan_summary(&scan_id);
    get_candidate_items(scan_id: String, group_id: String, offset: u32, limit: u32) -> CandidatePage = |e| e.candidate_items(&scan_id, &group_id, offset, limit);
    get_analysis(scan_id: String) -> AnalysisSummary = |e| e.analysis_summary(&scan_id);
    get_folder(scan_id: String, folder: u32) -> FolderView = |e| e.folder(&scan_id, folder);
    get_large_files(query: LargeFileQuery) -> LargeFilePage = |e| e.large_files(&query);
    get_duplicates(scan_id: String, offset: u32, limit: u32) -> DuplicatePage = |e| e.duplicates(&scan_id, offset, limit);
    reveal_item(scan_id: String, group_id: String, item: u32) -> () = |e| e.reveal(&scan_id, &group_id, item);
    open_tool(tool: SystemTool) -> () = |e| e.open_tool(tool);
    create_plan(request: PlanRequest) -> PlanPreview = |e| e.create_plan(&request);
    execute_plan(plan_id: String, digest: String) -> String = |e| e.execute_plan(&plan_id, &digest);
    get_report(job_id: String) -> CleanupReport = |e| e.report(&job_id);
    prepare_empty_bin() -> (RecycleBinInfo, String) = |e| e.prepare_empty_bin();
    empty_bin(ticket: String) -> () = |e| e.empty_bin(&ticket);
    get_quarantine() -> Vec<QuarantineEntry> = |e| e.quarantine();
    restore_entries(ids: Vec<String>) -> Vec<SkipReason> = |e| e.restore(&ids);
    purge_entries(ids: Vec<String>) -> Vec<SkipReason> = |e| e.purge(&ids);
    get_history() -> Vec<HistoryEntry> = |e| e.history();
    clear_history() -> () = |e| e.clear_history();
    get_settings() -> Settings = |e| e.settings();
    save_settings(settings: Settings) -> Settings = |e| e.save_settings(settings);
    get_exclusions() -> Vec<Exclusion> = |e| e.exclusions();
    get_running_jobs() -> Vec<JobProgress> = |e| Ok(e.running_jobs());
    get_saved_scans() -> Vec<SavedScan> = |e| Ok(e.saved_scans());
    open_scan(id: String) -> String = |e| e.open_scan(&id);
    delete_scans() -> () = |e| e.delete_scans();
    repair() -> String = |e| e.repair();
    remove_exclusion(id: i64) -> () = |e| e.remove_exclusion(id);
}

/// Native folder picker. The path goes straight to the engine.
fn pick(app: &AppHandle, title: &str) -> Option<PathBuf> {
    app.dialog().file().set_title(title).blocking_pick_folder().and_then(|p| p.into_path().ok())
}

#[tauri::command(async)]
fn pick_exclusion(app: AppHandle, engine: E<'_>) -> R<bool> {
    let Some(p) = pick(&app, "Choose a folder Cleanzo must never clean") else { return Ok(false) };
    out(engine.add_exclusion(&p)).map(|()| true)
}

/// Returns an opaque ID and a label to display.
#[tauri::command(async)]
fn pick_folder(app: AppHandle, engine: E<'_>) -> R<Option<(String, String)>> {
    let Some(p) = pick(&app, "Choose a folder to scan") else { return Ok(None) };
    out(engine.register_root(&p)).map(|id| Some((id, p.to_string_lossy().into_owned())))
}

pub fn handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        get_dashboard,
        get_disk_health,
        start_scan,
        cancel_job,
        get_job,
        get_scan_summary,
        get_candidate_items,
        get_analysis,
        get_folder,
        get_large_files,
        get_duplicates,
        reveal_item,
        open_tool,
        create_plan,
        execute_plan,
        get_report,
        prepare_empty_bin,
        empty_bin,
        get_quarantine,
        restore_entries,
        purge_entries,
        get_history,
        clear_history,
        get_settings,
        save_settings,
        get_exclusions,
        pick_exclusion,
        remove_exclusion,
        pick_folder,
        get_running_jobs,
        get_saved_scans,
        open_scan,
        delete_scans,
        repair,
    ]
}
