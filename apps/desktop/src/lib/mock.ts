/** Sample data for the browser preview and UI tests. Never part of a release build. */
import type { CandidateGroup } from "./bindings/CandidateGroup";
import type { JobProgress } from "./bindings/JobProgress";
import type { PlanRequest } from "./bindings/PlanRequest";
import type { QuarantineEntry } from "./bindings/QuarantineEntry";
import type { ScanKind } from "./bindings/ScanKind";
import type { Settings } from "./bindings/Settings";

const GB = 1024 ** 3;
const MB = 1024 ** 2;
const DAY = 86_400_000;
const now = Date.now();
const listeners = new Set<(p: JobProgress) => void>();
export const calls: { command: string; args: Record<string, unknown> }[] = [];

export function mockListen(h: (p: JobProgress) => void) {
  listeners.add(h);
  return () => void listeners.delete(h);
}

const group = (g: Partial<CandidateGroup> & Pick<CandidateGroup, "id" | "title">): CandidateGroup => ({
  owner: "Windows", category: "Temporary files", risk: "recommended", why: "Copies of web pages and images. Passwords, cookies, history and extensions are not included.",
  impact: "Websites load slower the first time you visit them again.", location: "C:\\Users\\sam\\AppData\\Local\\Example\\Cache", itemCount: 1200, bytes: 800 * MB,
  preselected: false, blockedReason: null, confidence: null, evidence: [], ...g,
});

const smart = [
  group({ id: "g0", title: "Old temporary files", risk: "safe", preselected: true, bytes: 3.4 * GB, itemCount: 8412, why: "Programs left these behind in your Temp folder. Nothing in each item has changed for at least the minimum age.", impact: "None expected. Programs create new temporary files when they need them.", location: "C:\\Users\\sam\\AppData\\Local\\Temp" }),
  group({ id: "g1", title: "DirectX shader cache", risk: "safe", preselected: true, bytes: 212 * MB, itemCount: 96, category: "Graphics cache", why: "Windows rebuilds compiled shaders when a game or app needs them.", impact: "Some games may load a little slower once.", location: "C:\\Users\\sam\\AppData\\Local\\D3DSCache" }),
];
const deep = [
  ...smart,
  group({ id: "g2", title: "Google Chrome cache", owner: "Google Chrome", category: "Browser cache", bytes: 1.9 * GB, itemCount: 22310, blockedReason: "Close chrome first, then scan again." }),
  group({ id: "g3", title: "npm download cache", owner: "npm", category: "Developer cache", bytes: 2.6 * GB, itemCount: 41200, why: "Package downloads that the tool fetches again when needed.", impact: "The next install needs internet access and takes longer.", location: "C:\\Users\\sam\\AppData\\Local\\npm-cache\\_cacache" }),
  group({ id: "g4", title: "Discord cache", owner: "Discord", category: "App cache", bytes: 640 * MB, itemCount: 3120, why: "Downloaded content and compiled code that the app creates again.", impact: "The app starts slower once." }),
];
const leftovers = [
  group({ id: "l0", title: "Audacity", owner: "Audacity Team", risk: "advanced", category: "App leftovers", bytes: 48 * MB, itemCount: 61, confidence: "high", why: "The app looks uninstalled, but this folder is still here.", impact: "You lose the app's old settings if you install it again. You can restore the folder from quarantine.", location: "C:\\Users\\sam\\AppData\\Roaming\\audacity", evidence: ["Audacity is known to use this folder", "Cleanzo saw this app installed earlier", "Not found in installed apps, Store apps, Start menu or running programs"] }),
  group({ id: "l1", title: "HandBrake", owner: "HandBrake Team", risk: "advanced", category: "App leftovers", bytes: 6 * MB, itemCount: 14, confidence: "medium", why: "The app looks uninstalled, but this folder is still here.", location: "C:\\Users\\sam\\AppData\\Roaming\\HandBrake", evidence: ["HandBrake is known to use this folder", "Cleanzo has no record of when it was removed"] }),
  group({ id: "l2", title: "fieldnotes", owner: "", risk: "advanced", category: "App leftovers", bytes: 310 * MB, itemCount: 902, confidence: "low", location: "C:\\Users\\sam\\AppData\\Local\\fieldnotes", blockedReason: "Not enough evidence to know which app owns this folder.", evidence: ["No installed app matches this name"] }),
];
const groupsOf = (kind: string) => (kind === "leftovers" ? leftovers : kind === "deep" ? deep : smart);

const folders = ["Users", "Program Files", "Windows", "Games", "Program Files (x86)", "ProgramData", "dev", "Recovery"].map((name, i) => ({
  id: i + 1, name, bytes: [214, 96, 41, 38, 22, 14, 9, 1][i]! * GB, allocated: [214, 96, 41, 38, 22, 14, 9, 1][i]! * GB, files: 12000 * (8 - i), folders: 900 * (8 - i), hasChildren: i < 6, change: [6.2, 0, -1.5, 21, 0, 0.3, 2, 0][i]! * GB,
}));
const root = { id: 0, name: "C:\\", bytes: 437 * GB, allocated: 429 * GB, files: 1_204_331, folders: 180_224, hasChildren: true, change: 28 * GB };
const files = Array.from({ length: 60 }, (_, i) => ({
  id: i, name: ["trip-footage.mp4", "windows11.iso", "archive-2023.zip", "dataset.csv", "podcast-raw.wav", "hiberfil.sys"][i % 6]!.replace(".", i > 5 ? `-${i}.` : "."),
  folder: ["C:\\Users\\sam\\Videos", "C:\\Users\\sam\\Downloads", "D:\\Backup", "D:\\Work", "D:\\Audio", "C:\\"][i % 6]!,
  bytes: (18 * GB) / (i + 1), modifiedMs: now - i * 11 * DAY, protectedReason: i % 6 === 5 ? "Windows system area" : null,
}));
const dups = Array.from({ length: 6 }, (_, i) => ({
  id: `d${i}`, bytesEach: (900 - i * 120) * MB, reclaimable: (900 - i * 120) * MB * (i === 0 ? 2 : 1),
  members: ["D:\\Photos\\2024", "C:\\Users\\sam\\Downloads", "D:\\Backup\\phone"].slice(0, i === 0 ? 3 : 2).map((d, j) => ({
    id: j, path: `${d}\\clip-${i + 1}.mp4`, modifiedMs: now - (400 - j * 90) * DAY, suggestedKeeper: j === 0, protectedReason: null,
  })),
}));
let held: QuarantineEntry[] = [
  { id: "a".repeat(32), batchId: "b".repeat(32), originalPath: "C:\\Users\\sam\\AppData\\Roaming\\obs-studio", bytes: 84 * MB, isDir: true, reason: "Leftover from OBS Studio", createdMs: now - 2 * DAY, expiresMs: now + 5 * DAY, state: "held" },
  { id: "c".repeat(32), batchId: "d".repeat(32), originalPath: "C:\\Users\\sam\\AppData\\Roaming\\vlc", bytes: 3 * MB, isDir: true, reason: "Leftover from VLC media player", createdMs: now - 9 * DAY, expiresMs: now - 2 * DAY, state: "held" },
];
let settings: Settings = { theme: "system", tempAgeDays: 7, quarantineDays: 7, quarantineCapMb: 2048, historyDays: 90, keepCacheInQuarantine: false, keepScans: true };
let saved = [
  { id: "scan-analysis", root: "C:\\", finishedMs: now - 2 * DAY, bytes: 437 * GB, files: 1_204_331, storedBytes: 14 * MB, connected: true },
  { id: "scan-old", root: "E:\\Archive", finishedMs: now - 40 * DAY, bytes: 88 * GB, files: 20_113, storedBytes: 1 * MB, connected: false },
];
/** Tests switch this off to see the first run. */
export const forgetSaved = () => (saved = []);
let broken = false;
export const breakDatabase = () => (broken = true);
let exclusions = [{ id: 1, path: "C:\\Users\\sam\\AppData\\Local\\Temp\\render-jobs" }];
const history = [
  { id: 2, atMs: now - 3 * DAY, title: "Cleaned", detail: "Old temporary files, DirectX shader cache", removedCount: 6120, removedBytes: 2.1 * GB, skippedCount: 14, freeDelta: 2.0 * GB },
  { id: 1, atMs: now - 9 * DAY, title: "Moved to quarantine", detail: "VLC media player", removedCount: 1, removedBytes: 3 * MB, skippedCount: 0, freeDelta: 0 },
];

let job = 0;
let planned: { count: number; bytes: number; action: PlanRequest["action"] } = { count: 0, bytes: 0, action: "deletePermanently" };
const cancelled = new Set<string>();

function runJob(kind: string, phase: string, resultId: string, total: number | null) {
  const jobId = `job-${++job}`;
  let step = 0;
  const steps = import.meta.env.MODE === "test" ? 1 : 12;
  const tick = () => {
    step++;
    const stop = cancelled.has(jobId);
    const done = step > steps || stop;
    listeners.forEach((l) =>
      l({
        jobId, kind, state: stop ? "cancelled" : done ? "completed" : "running", sequence: step, phase, items: total ? Math.min(total, Math.round((total * step) / steps)) : step * 1830,
        bytes: step * 260 * MB, total, elapsedMs: step * 150, resultId: done ? (resultId === "job" ? jobId : resultId) : null, error: null,
      }),
    );
    if (!done) setTimeout(tick, import.meta.env.MODE === "test" ? 1 : 150);
  };
  setTimeout(tick, 1);
  return jobId;
}

export async function mockInvoke(command: string, args: Record<string, unknown>): Promise<unknown> {
  calls.push({ command, args });
  switch (command) {
    case "get_dashboard":
      return {
        volumes: [
          { id: "v1", mount: "C:\\", label: "Windows", fileSystem: "NTFS", totalBytes: 476 * GB, freeBytes: 39 * GB, isSystem: true, supportsCleanup: true },
          { id: "v2", mount: "D:\\", label: "Data", fileSystem: "NTFS", totalBytes: 1863 * GB, freeBytes: 1204 * GB, isSystem: false, supportsCleanup: true },
          { id: "v3", mount: "G:\\", label: "Camera", fileSystem: "exFAT", totalBytes: 465 * GB, freeBytes: 286 * GB, isSystem: false, supportsCleanup: false },
        ],
        recycleBin: { items: 214, bytes: 5.2 * GB }, quarantineBytes: held.reduce((a, h) => a + h.bytes, 0), quarantineCount: held.length,
        lastCleanup: history[0], lastScan: null, mutationDisabled: broken ? "Cleaning is off because the safety journal could not be opened: the database failed its integrity check." : null, appVersion: "0.2.0",
      };
    case "get_disk_health":
      return [
        { name: "Example NVMe 512GB", mediaType: "Solid state", busType: "NVMe", sizeBytes: 476 * GB, health: "Not reported" },
        { name: "Example HDD 2TB", mediaType: "Hard disk", busType: "SATA", sizeBytes: 1863 * GB, health: "No failure predicted" },
      ];
    case "start_scan":
      return runJob(`scan:${args.kind as ScanKind}`, "Checking known cache locations", `scan-${args.kind as string}`, null);
    case "get_running_jobs":
      return [];
    case "get_saved_scans":
      return saved;
    case "open_scan":
      return args.id;
    case "delete_scans":
      saved = [];
      return;
    case "repair":
      broken = false;
      return "Cleaning is on again. Your settings and excluded folders were kept.";
    case "cancel_job":
      return void cancelled.add(args.jobId as string);
    case "get_scan_summary": {
      const kind = (args.scanId as string).slice(5);
      return { scanId: args.scanId, kind, finishedMs: now, elapsedMs: 1840, groups: groupsOf(kind), protectedCount: 37, inaccessibleCount: 2, cancelled: false };
    }
    case "get_candidate_items":
      return { total: 8412, items: Array.from({ length: 200 }, (_, i) => ({ id: (args.offset as number) + i, path: `C:\\Users\\sam\\AppData\\Local\\Temp\\setup-${i}\\payload-${i}.tmp`, bytes: (200 - i) * MB, modifiedMs: now - (i + 8) * DAY })) };
    case "get_analysis":
      return {
        scanId: args.scanId, root: "C:\\", bytes: root.bytes, allocated: root.allocated, files: root.files, folders: root.folders, inaccessible: 41, linksSkipped: 86, cloudOnly: 1290, hardLinkBytes: 8 * GB, elapsedMs: 21400, cancelled: false, finishedMs: now - 2 * DAY, previousMs: now - 9 * DAY, cleanedSince: false,
        types: [["Apps and libraries", 128], ["Video", 96], ["Data and packs", 81], ["Images", 44], ["Disk images", 31], ["Archives", 24], ["Documents", 9], ["Other", 24]].map(([name, gb]) => ({ name, bytes: (gb as number) * GB, files: 1000 })),
      };
    case "get_folder": {
      const id = args.folder as number;
      const node = id === 0 ? root : folders[id - 1] ?? folders[0]!;
      const children = id === 0 ? folders : folders.slice(0, 5).map((f, i) => ({ ...f, id: f.id, name: `Folder ${i + 1}`, bytes: node.bytes / (i + 2), hasChildren: i < 2 }));
      return { scanId: args.scanId, node, path: id === 0 ? "C:\\" : `C:\\${node.name}`, breadcrumbs: id === 0 ? [] : [root], children, ownFileBytes: 2 * GB, ownFileCount: 12 };
    }
    case "get_large_files": {
      const q = args.query as { minBytes: number; search: string };
      const hits = files.filter((f) => f.bytes >= q.minBytes && f.name.includes(q.search.toLowerCase()));
      return { total: hits.length, bytes: hits.reduce((a, f) => a + f.bytes, 0), items: hits };
    }
    case "get_duplicates":
      return { scanId: args.scanId, totalGroups: dups.length, reclaimable: dups.reduce((a, d) => a + d.reclaimable, 0), cancelled: false, groups: args.offset === 0 ? dups : [] };
    case "create_plan": {
      const r = args.request as PlanRequest;
      const all = [...deep, ...leftovers];
      const groups = r.selections.map((s) => {
        const g = all.find((x) => x.id === s.groupId);
        const n = s.only?.length ?? (g?.itemCount ?? 1) - s.except.length;
        return { title: g?.title ?? "Chosen files", itemCount: n, bytes: g?.bytes ?? n * 700 * MB };
      });
      planned = { count: groups.reduce((a, g) => a + g.itemCount, 0), bytes: groups.reduce((a, g) => a + g.bytes, 0), action: r.action };
      return { planId: "p1", digest: "sealed", action: r.action, itemCount: planned.count, bytes: planned.bytes, rejectedCount: 0, expiresMs: now + 900_000, groups, paths: r.action === "recycleBin" ? r.selections.flatMap((s) => (s.only ?? []).map((i) => (s.groupId === "files" ? `${files[i]!.folder}\\${files[i]!.name}` : dups.find((d) => d.id === s.groupId)!.members[i]!.path))) : [] };
    }
    case "execute_plan":
      return runJob("cleanup", "Deleting", "job", planned.count);
    case "get_report":
      return {
        action: planned.action, finishedMs: now, removedCount: planned.count - 3, removedBytes: planned.bytes, skippedCount: 3, failedCount: 0, freeBefore: 39 * GB, freeAfter: 39 * GB + (planned.action === "deletePermanently" ? planned.bytes : 0), cancelled: false,
        nextScanId: planned.action === "recycleBin" ? "scan-next" : null,
        reasons: [{ reason: "In use by another program", count: 3, example: "C:\\Users\\sam\\AppData\\Local\\Temp\\app\\lock.tmp" }],
      };
    case "prepare_empty_bin":
      return [{ items: 214, bytes: 5.2 * GB }, "ticket"];
    case "get_quarantine":
      return held;
    case "restore_entries":
    case "purge_entries":
      held = held.filter((h) => !(args.ids as string[]).includes(h.id));
      return [];
    case "get_history":
      return history;
    case "get_settings":
      return settings;
    case "save_settings":
      return (settings = args.settings as Settings);
    case "get_exclusions":
      return exclusions;
    case "remove_exclusion":
      exclusions = exclusions.filter((e) => e.id !== args.id);
      return;
    case "pick_folder":
      return ["f1", "D:\\Work"];
    default:
      return null;
  }
}
