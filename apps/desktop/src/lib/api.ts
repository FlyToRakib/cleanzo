import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AnalysisSummary } from "./bindings/AnalysisSummary";
import type { CandidatePage } from "./bindings/CandidatePage";
import type { CleanupReport } from "./bindings/CleanupReport";
import type { Dashboard } from "./bindings/Dashboard";
import type { DiskHealth } from "./bindings/DiskHealth";
import type { DuplicatePage } from "./bindings/DuplicatePage";
import type { Exclusion } from "./bindings/Exclusion";
import type { FolderView } from "./bindings/FolderView";
import type { HistoryEntry } from "./bindings/HistoryEntry";
import type { JobProgress } from "./bindings/JobProgress";
import type { LargeFilePage } from "./bindings/LargeFilePage";
import type { LargeFileQuery } from "./bindings/LargeFileQuery";
import type { PlanPreview } from "./bindings/PlanPreview";
import type { PlanRequest } from "./bindings/PlanRequest";
import type { QuarantineEntry } from "./bindings/QuarantineEntry";
import type { RecycleBinInfo } from "./bindings/RecycleBinInfo";
import type { SavedScan } from "./bindings/SavedScan";
import type { ScanKind } from "./bindings/ScanKind";
import type { ScanSummary } from "./bindings/ScanSummary";
import type { Settings } from "./bindings/Settings";
import type { SkipReason } from "./bindings/SkipReason";
import type { SystemTool } from "./bindings/SystemTool";

const inApp = "__TAURI_INTERNALS__" in window;

async function invoke<T>(command: string, args: Record<string, unknown> = {}): Promise<T> {
  // Browser preview and UI tests use sample data. Release builds drop this line and the file.
  if (import.meta.env.DEV && !inApp) return (await import("./mock")).mockInvoke(command, args) as Promise<T>;
  return tauriInvoke<T>(command, args);
}

export async function onJob(handler: (p: JobProgress) => void): Promise<() => void> {
  // Browser preview and UI tests use sample data. Release builds drop this line and the file.
  if (import.meta.env.DEV && !inApp) return (await import("./mock")).mockListen(handler);
  return listen<JobProgress>("job", (e) => handler(e.payload));
}

/** The user tried to close the window while files are being changed. */
export async function onBusy(handler: () => void): Promise<() => void> {
  if (!inApp) return () => undefined;
  return listen("busy", handler);
}

export const api = {
  dashboard: () => invoke<Dashboard>("get_dashboard"),
  diskHealth: () => invoke<DiskHealth[]>("get_disk_health"),
  startScan: (kind: ScanKind, roots: string[] = []) => invoke<string>("start_scan", { kind, roots }),
  runningJobs: () => invoke<JobProgress[]>("get_running_jobs"),
  savedScans: () => invoke<SavedScan[]>("get_saved_scans"),
  openScan: (id: string) => invoke<string>("open_scan", { id }),
  deleteScans: () => invoke<void>("delete_scans"),
  repair: () => invoke<string>("repair"),
  cancel: (jobId: string) => invoke<void>("cancel_job", { jobId }),
  summary: (scanId: string) => invoke<ScanSummary>("get_scan_summary", { scanId }),
  items: (scanId: string, groupId: string, offset: number, limit: number) =>
    invoke<CandidatePage>("get_candidate_items", { scanId, groupId, offset, limit }),
  analysis: (scanId: string) => invoke<AnalysisSummary>("get_analysis", { scanId }),
  folder: (scanId: string, folder: number) => invoke<FolderView>("get_folder", { scanId, folder }),
  largeFiles: (query: LargeFileQuery) => invoke<LargeFilePage>("get_large_files", { query }),
  duplicates: (scanId: string, offset: number, limit: number) =>
    invoke<DuplicatePage>("get_duplicates", { scanId, offset, limit }),
  reveal: (scanId: string, groupId: string, item: number) => invoke<void>("reveal_item", { scanId, groupId, item }),
  openTool: (tool: SystemTool) => invoke<void>("open_tool", { tool }),
  createPlan: (request: PlanRequest) => invoke<PlanPreview>("create_plan", { request }),
  executePlan: (planId: string, digest: string) => invoke<string>("execute_plan", { planId, digest }),
  report: (jobId: string) => invoke<CleanupReport>("get_report", { jobId }),
  prepareEmptyBin: () => invoke<[RecycleBinInfo, string]>("prepare_empty_bin"),
  emptyBin: (ticket: string) => invoke<void>("empty_bin", { ticket }),
  quarantine: () => invoke<QuarantineEntry[]>("get_quarantine"),
  restore: (ids: string[]) => invoke<SkipReason[]>("restore_entries", { ids }),
  purge: (ids: string[]) => invoke<SkipReason[]>("purge_entries", { ids }),
  history: () => invoke<HistoryEntry[]>("get_history"),
  clearHistory: () => invoke<void>("clear_history"),
  settings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  exclusions: () => invoke<Exclusion[]>("get_exclusions"),
  pickExclusion: () => invoke<boolean>("pick_exclusion"),
  removeExclusion: (id: number) => invoke<void>("remove_exclusion", { id }),
  pickFolder: () => invoke<[string, string] | null>("pick_folder"),
};
