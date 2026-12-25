import { create } from "zustand";
import { api, onJob } from "./api";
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
  | { stage: "running"; plan: PlanPreview }
  | { stage: "done"; report: CleanupReport }
  | { stage: "error"; message: string };

interface State {
  page: Page;
  theme: Theme;
  /** Latest progress by job kind, such as `scan:smart` or `cleanup`. */
  jobs: Record<string, JobProgress>;
  /** Result ID of the latest finished scan of each kind. */
  scans: Partial<Record<ScanKind, string>>;
  flow: Flow | null;
  flowKind: ScanKind | null;
  notice: string | null;
  /** Changes whenever stored data may have changed, so pages reload. */
  revision: number;
  go: (page: Page) => void;
  setTheme: (theme: Theme) => void;
  notify: (message: string | null) => void;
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
  revision: 0,
  go: (page) => set({ page, notice: null }),
  setTheme: (theme) => set({ theme }),
  notify: (notice) => set({ notice }),
  touch: () => set((s) => ({ revision: s.revision + 1 })),
  scan: async (kind, roots = []) => {
    set({ notice: null });
    try {
      await api.startScan(kind, roots);
    } catch (e) {
      set({ notice: message(e) });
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
    set({ flow: { stage: "running", plan: flow.plan } });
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
      if (p.state === "failed") set({ notice: p.error ?? "The scan failed." });
      get().touch();
    } else if (p.kind === "cleanup") {
      const kind = get().flowKind;
      if (p.state === "failed" || !p.resultId) {
        set({ flow: { stage: "error", message: p.error ?? "The cleanup did not finish." } });
      } else {
        api.report(p.resultId).then(
          (report) => set({ flow: { stage: "done", report } }),
          (e) => set({ flow: { stage: "error", message: message(e) } }),
        );
      }
      // The engine drops used results; forget them here too.
      if (kind) set((s) => ({ scans: { ...s.scans, [kind]: undefined } }));
      get().touch();
    }
  },
}));

export const running = (jobs: Record<string, JobProgress>, kind: string) => {
  const j = jobs[kind];
  return j?.state === "running" ? j : undefined;
};

export const connect = () => onJob((p) => useApp.getState().onJob(p));
