const COMMANDS: &[&str] = &[
    "get_dashboard",
    "get_disk_health",
    "start_scan",
    "cancel_job",
    "get_job",
    "get_scan_summary",
    "get_candidate_items",
    "get_analysis",
    "get_folder",
    "get_large_files",
    "get_duplicates",
    "reveal_item",
    "open_tool",
    "create_plan",
    "execute_plan",
    "get_report",
    "prepare_empty_bin",
    "empty_bin",
    "get_quarantine",
    "restore_entries",
    "purge_entries",
    "get_history",
    "clear_history",
    "get_settings",
    "save_settings",
    "get_exclusions",
    "pick_exclusion",
    "remove_exclusion",
    "pick_folder",
    "get_running_jobs",
    "get_saved_scans",
    "open_scan",
    "delete_scans",
    "repair",
];

fn main() {
    // Only commands named here exist for the web view, and only as far as the capability allows.
    let manifest = tauri_build::AppManifest::new().commands(COMMANDS);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).expect("tauri build script");
}
