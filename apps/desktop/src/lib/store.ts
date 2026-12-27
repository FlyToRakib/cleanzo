import { create } from "zustand";
import { api, onBusy, onJob } from "./api";
import type { CleanupReport } from "./bindings/CleanupReport";
import type { JobProgress } from "./bindings/JobProgress";
import type { PlanPreview } from "./bindings/PlanPreview";
import type { PlanRequest } from "./bindings/PlanRequest";
import type { ScanKind } from "./bindings/ScanKind";
import type { Theme } from "./bindings/Theme";

export type Page =
  | "overview" | "smart" | "deep" | "leftovers" | "analyzer" | "large" | "duplicates" | "health" | "quarantine" | "activity" | "settings";

export type Flow =
  | { stage: "planning" }
  | { stage: "review"; plan: PlanPreview }
  /** Without a plan when the window was reloaded during a cleanup. */
  | { stage: "running"; plan: PlanPreview | null }
  | { stage: "done"; report: CleanupReport }
  | { stage: "error"; message: string };

export type Tone = "good" | "warn";

interface State {
  page: Page;
  theme: Theme;
  /** Latest progress by job kind, such as `scan:smart` or `cleanup`. */
  jobs: Record<string, JobProgress>;
  /** Result ID of the latest finished scan of each kind. */
  scans: Partial<Record<ScanKind, string>>;
  flow: Flow | null;
  flowKind: ScanKind | null;
  notice: { text: string; tone: Tone } | null;
  /** The user tried to close the window during a cleanup. */
  closing: boolean;
  /** Changes whenever stored data may have changed, so pages reload. */
  revision: number;
  go: (page: Page) => void;
  setTheme: (theme: Theme) => void;
  notify: (message: string | null, tone?: Tone) => void;
  touch: () => void;
  scan: (kind: ScanKind, roots?: string[]) => Promise<void>;
  review: (kind: ScanKind, request: PlanRequest) => Promise<void>;
  approve: () => Promise<void>;
  closeFlow: () => void;
  onJob: (p: JobProgress) => void;
}

export const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : "Something went wrong.");

export const useApp = create<State>((set, get) => ({
  page: "overview",
  theme: "system",
  jobs: {},
  scans: {},
  flow: null,
  flowKind: null,
  notice: null,
  closing: false,
  revision: 0,
  go: (page) => set({ page, notice: null }),
  setTheme: (theme) => set({ theme }),
  notify: (text, tone = "warn") => set({ notice: text === null ? null : { text, tone } }),
  touch: () => set((s) => ({ revision: s.revision + 1 })),
  scan: async (kind, roots = []) => {
    set({ notice: null });
    try {
      await api.startScan(kind, roots);
    } catch (e) {
      get().notify(message(e));
    }
  },
  review: async (flowKind, request) => {
    set({ flow: { stage: "planning" }, flowKind });
    try {
      set({ flow: { stage: "review", plan: await api.createPlan(request) } });
    } catch (e) {
      set({ flow: { stage: "error", message: message(e) } });
    }
  },
  approve: async () => {
    const { flow } = get();
    if (flow?.stage !== "review") return;
    set({ flow: { stage: "running", plan: flow.plan }, closing: false });
    try {
      await api.executePlan(flow.plan.planId, flow.plan.digest);
    } catch (e) {
      set({ flow: { stage: "error", message: message(e) } });
    }
  },
  closeFlow: () => {
    if (get().flow?.stage !== "running") set({ flow: null });
  },
  onJob: (p) => {
    const previous = get().jobs[p.kind];
    if (previous?.jobId === p.jobId && previous.sequence > p.sequence) return;
    set((s) => ({ jobs: { ...s.jobs, [p.kind]: p } }));
    if (p.state === "running") return;
    if (p.kind.startsWith("scan:")) {
      const kind = p.kind.slice(5) as ScanKind;
      if (p.resultId) {
        const id = p.resultId;
        set((s) => ({ scans: { ...s.scans, [kind]: id } }));
      }
      if (p.state === "failed") get().notify(p.error ?? "The scan failed.");
      get().touch();
    } else if (p.kind === "cleanup") {
      const kind = get().flowKind;
      // The engine drops used results, or hands back a shorter list to carry on from.
      const next = (id?: string) =>
        kind && set((s) => ({ scans: { ...s.scans, ...(kind === "smart" || kind === "deep" ? { smart: undefined, deep: undefined } : { [kind]: id }) } }));
      if (p.state === "failed" || !p.resultId) {
        set({ flow: { stage: "error", message: p.error ?? "The cleanup did not finish." } });
        next();
      } else {
        api.report(p.resultId).then(
          (report) => {
            set({ flow: { stage: "done", report } });
            next(report.nextScanId ?? undefined);
          },
          (e) => {
            set({ flow: { stage: "error", message: message(e) } });
            next();
          },
        );
      }
      get().touch();
    }
  },
}));

export const running = (jobs: Record<string, JobProgress>, kind: string) => {
  const j = jobs[kind];
  return j?.state === "running" ? j : undefined;
};

/** Follow the engine. Jobs that started before a reload are picked up again. */
export async function connect(): Promise<() => void> {
  const stops = await Promise.all([onJob((p) => useApp.getState().onJob(p)), onBusy(() => useApp.setState({ closing: true }))]);
  const jobs = await api.runningJobs().catch(() => []);
  for (const j of jobs ?? []) {
    useApp.getState().onJob(j);
    if (j.kind === "cleanup" && !useApp.getState().flow) useApp.setState({ flow: { stage: "running", plan: null } });
  }
  return () => stops.forEach((s) => s());
}
