import { ArrowRight, HardDrive, Sparkles } from "lucide-react";
import { useState } from "react";
import { Button, Header, Modal, Notice, Panel, ScanProgress } from "../components/ui";
import { api } from "../lib/api";
import type { VolumeInfo } from "../lib/bindings/VolumeInfo";
import { bytes, dateTime, plural } from "../lib/format";
import { type Page, message, running, useApp } from "../lib/store";
import { useLoad } from "../lib/useLoad";

const LOW_SPACE = 0.1;

function Drive({ v }: { v: VolumeInfo }) {
  const used = v.totalBytes - v.freeBytes;
  const low = v.freeBytes / v.totalBytes < LOW_SPACE;
  return (
    <li className="py-4 first:pt-0 last:pb-0">
      <div className="mb-2 flex items-end justify-between gap-4">
        <div className="flex items-center gap-2.5">
          <HardDrive size={18} className="text-muted" />
          <span className="font-semibold">
            {v.label || "Local disk"} ({v.mount.slice(0, 2)})
          </span>
          {low && <span className="text-warn">Low on space</span>}
        </div>
        <span className="nums">
          <strong className="text-lg font-semibold">{bytes(v.freeBytes)}</strong> <span className="text-muted">free of {bytes(v.totalBytes)}</span>
        </span>
      </div>
      <div className="h-4 overflow-hidden rounded-md bg-sunken" role="img" aria-label={`${bytes(used)} used of ${bytes(v.totalBytes)}`}>
        <div className={`h-full ${low ? "bg-warn" : "bg-used"}`} style={{ width: `${(used / v.totalBytes) * 100}%` }} />
      </div>
    </li>
  );
}

function BinDialog({ onClose }: { onClose: () => void }) {
  const { touch, notify } = useApp();
  const { data } = useLoad(api.prepareEmptyBin, "bin");
  const empty = async () => {
    if (!data) return;
    try {
      await api.emptyBin(data[1]);
      notify("The Recycle Bin is empty.", "good");
    } catch (e) {
      notify(message(e));
    }
    onClose();
    touch();
  };
  return (
    <Modal
      title="Empty the Recycle Bin?"
      description={data ? `${plural(data[0].items, "item")}, ${bytes(data[0].bytes)}, on all drives. This cannot be undone.` : "Checking the Recycle Bin"}
      onClose={onClose}
      footer={
        <>
          <Button onClick={() => void api.openTool("recycleBin")}>Look inside first</Button>
          <Button variant="danger" disabled={!data || data[0].items === 0} onClick={() => void empty()}>
            Empty permanently
          </Button>
        </>
      }
    />
  );
}

export function Overview() {
  const { go, scan, jobs, scans, touch, notify } = useApp();
  const { data, error } = useLoad(api.dashboard, "dashboard");
  const repair = () => api.repair().then((m) => { notify(m, "good"); touch(); }, (e) => notify(message(e)));
  const [bin, setBin] = useState(false);
  const job = running(jobs, "scan:smart");
  const summary = useLoad(async () => (scans.smart ? api.summary(scans.smart) : null), scans.smart ?? "none").data;
  const found = summary?.groups.reduce((a, g) => a + (g.blockedReason ? 0 : g.bytes), 0) ?? 0;

  const line = (title: string, detail: string, action: string, onClick: () => void, disabled = false) => (
    <li className="flex items-center justify-between gap-4 px-5 py-3.5">
      <div className="min-w-0">
        <div className="font-medium">{title}</div>
        <div className="nums truncate text-muted">{detail}</div>
      </div>
      <Button onClick={onClick} disabled={disabled}>
        {action}
      </Button>
    </li>
  );
  const explore: [string, string, Page][] = [
    ["Find what uses the most space", "Folder map of any drive", "analyzer"],
    ["Find duplicate files", "Compared byte for byte", "duplicates"],
    ["Find leftovers from removed apps", "With the evidence for each one", "leftovers"],
  ];

  return (
    <>
      <Header title="Your storage">See what uses space, then choose what to clean. Nothing is removed until you approve it.</Header>
      {error && <Notice tone="danger">{error}</Notice>}
      {data?.mutationDisabled && (
        <Notice tone="danger">
          {data.mutationDisabled} Scanning still works. Repair starts a new safety log and keeps the damaged one, your settings and your quarantine.
          <div className="mt-3">
            <Button onClick={() => void repair()}>Repair</Button>
          </div>
        </Notice>
      )}
      <div className="grid grid-cols-[minmax(0,3fr)_minmax(0,2fr)] gap-5">
        <Panel className="p-6" label="Drives">
          <ul className="divide-y divide-line">{data?.volumes.map((v) => <Drive key={v.id} v={v} />)}</ul>
        </Panel>
        <section className="flex flex-col justify-between rounded-xl bg-accent p-6 text-accent-ink" aria-label="Smart Clean">
          {summary && !job ? (
            <div>
              <div className="nums text-4xl font-semibold tracking-tight">{bytes(found)}</div>
              <p className="mt-1 opacity-90">{found > 0 ? "of disposable files found and ready to review." : "Your temporary files are already tidy."}</p>
            </div>
          ) : (
            <div>
              <Sparkles size={26} />
              <h2 className="mt-3 text-xl font-semibold">Find safe space to free</h2>
              <p className="mt-1 opacity-90">Checks old temporary files and rebuildable system caches. Takes a few seconds.</p>
            </div>
          )}
          <button
            type="button"
            disabled={!!job}
            onClick={() => (summary && found > 0 ? go("smart") : void scan("smart"))}
            className="mt-6 inline-flex min-h-10 items-center justify-center gap-2 rounded-lg bg-accent-ink px-4 font-semibold text-accent disabled:opacity-60"
          >
            {job ? "Scanning" : summary && found > 0 ? "Review files" : "Scan now"}
            {summary && found > 0 && <ArrowRight size={17} />}
          </button>
        </section>
      </div>
      {job && (
        <div className="mt-5">
          <ScanProgress job={job} />
        </div>
      )}
      <div className="mt-5 grid grid-cols-2 gap-5">
        <Panel label="Stored items">
          <ul className="divide-y divide-line">
            {data?.recycleBin && line("Recycle Bin", `${plural(data.recycleBin.items, "item")}, ${bytes(data.recycleBin.bytes)}`, "Empty", () => setBin(true), data.recycleBin.items === 0)}
            {data && line("Quarantine", `${plural(data.quarantineCount, "item")}, ${bytes(data.quarantineBytes)}`, "Open", () => go("quarantine"))}
            {data && line("Last cleanup", data.lastCleanup ? `${bytes(data.lastCleanup.removedBytes)} on ${dateTime(data.lastCleanup.atMs)}` : "None yet", "Activity", () => go("activity"))}
          </ul>
        </Panel>
        <Panel label="Explore">
          <ul className="divide-y divide-line">{explore.map(([t, d, p]) => <div key={p}>{line(t, d, "Open", () => go(p))}</div>)}</ul>
        </Panel>
      </div>
      {bin && <BinDialog onClose={() => setBin(false)} />}
    </>
  );
}
