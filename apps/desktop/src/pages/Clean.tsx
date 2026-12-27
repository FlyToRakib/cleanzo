import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronDown, FolderOpen, Layers, PackageX, Sparkles } from "lucide-react";
import { useRef, useState } from "react";
import { Button, Checkbox, Empty, Header, Modal, Notice, Panel, ScanProgress, Tag } from "../components/ui";
import { api } from "../lib/api";
import type { CandidateGroup } from "../lib/bindings/CandidateGroup";
import type { CandidateItem } from "../lib/bindings/CandidateItem";
import type { ScanSummary } from "../lib/bindings/ScanSummary";
import { bytes, date, duration, plural } from "../lib/format";
import { message, running, useApp } from "../lib/store";
import { useLoad } from "../lib/useLoad";

type Kind = "smart" | "deep" | "leftovers";

const copy = {
  smart: { title: "Smart Clean", icon: <Sparkles size={26} />, intro: "Old temporary files and rebuildable system caches. These are safe to select by default.", start: "Find disposable files", hint: "Only files that have been idle for at least 7 days are listed." },
  deep: { title: "Deep Clean", icon: <Layers size={26} />, intro: "Browser, app and developer caches. Cleaning them is safe, but apps may start slower or download again.", start: "Look deeper", hint: "A cache stays locked while its app is open. Close the app and it unlocks by itself." },
  leftovers: { title: "App Leftovers", icon: <PackageX size={26} />, intro: "Folders that removed apps left behind. Review each one. They move to quarantine, so you can get them back.", start: "Find leftover folders", hint: "Cleanzo compares your app folders with every installed app it can find." },
} satisfies Record<Kind, object>;

export function Clean({ kind }: { kind: Kind }) {
  const { scan, scans, jobs } = useApp();
  const t = copy[kind];
  const job = running(jobs, `scan:${kind}`);
  const id = scans[kind];
  const { data, error } = useLoad(async () => (id ? api.summary(id) : null), id ?? "none");
  return (
    <>
      <Header title={t.title} actions={data && !job && <Button onClick={() => void scan(kind)}>Scan again</Button>}>
        {t.intro}
      </Header>
      {error && <Notice>{error}</Notice>}
      {job ? (
        <ScanProgress job={job} />
      ) : !data ? (
        <Empty icon={t.icon} title={t.start} action={<Button variant="primary" onClick={() => void scan(kind)}>Start scan</Button>}>
          {t.hint} Scanning only reads.
        </Empty>
      ) : data.groups.length === 0 ? (
        <Empty icon={t.icon} title="Nothing to clean here">
          {kind === "leftovers" ? "No leftover folders were found." : "Everything found is recent, in use or protected."}
        </Empty>
      ) : (
        <Results key={data.scanId} kind={kind} summary={data} />
      )}
    </>
  );
}

function Results({ kind, summary }: { kind: Kind; summary: ScanSummary }) {
  const review = useApp((s) => s.review);
  const settings = useLoad(api.settings, "settings").data;
  const [selected, setSelected] = useState(() => new Set(summary.groups.filter((g) => g.preselected).map((g) => g.id)));
  const [except, setExcept] = useState<Record<string, Set<number>>>({});
  const [skippedBytes, setSkippedBytes] = useState<Record<string, number>>({});
  const [files, setFiles] = useState<CandidateGroup | null>(null);
  const [keepCopy, setKeepCopy] = useState<boolean | null>(null);
  const quarantine = kind === "leftovers" || (keepCopy ?? settings?.keepCacheInQuarantine ?? false);

  const chosen = summary.groups.filter((g) => selected.has(g.id) && !g.blockedReason);
  const total = chosen.reduce((a, g) => a + g.bytes - (skippedBytes[g.id] ?? 0), 0);
  const toggle = (id: string, on: boolean) =>
    setSelected((s) => {
      const next = new Set(s);
      if (on) next.add(id);
      else next.delete(id);
      return next;
    });
  const toggleFile = (g: CandidateGroup, f: CandidateItem, on: boolean) => {
    setExcept((e) => {
      const next = new Set(e[g.id]);
      if (on) next.delete(f.id);
      else next.add(f.id);
      return { ...e, [g.id]: next };
    });
    setSkippedBytes((s) => ({ ...s, [g.id]: (s[g.id] ?? 0) + (on ? -f.bytes : f.bytes) }));
  };
  const start = () =>
    void review(kind, {
      scanId: summary.scanId,
      action: quarantine ? "quarantine" : "deletePermanently",
      selections: chosen.map((g) => ({ groupId: g.id, only: null, except: [...(except[g.id] ?? [])] })),
    });

  return (
    <>
      {summary.cancelled && <Notice>You stopped this scan, so the list is incomplete.</Notice>}
      <Panel label="Scan results">
        <ul className="divide-y divide-line">
          {summary.groups.map((g) => (
            <Group key={g.id} g={g} scanId={summary.scanId} checked={selected.has(g.id) && !g.blockedReason} left={except[g.id]?.size ?? 0} onToggle={(on) => toggle(g.id, on)} onFiles={kind === "leftovers" ? undefined : () => setFiles(g)} />
          ))}
        </ul>
      </Panel>
      <p className="nums mt-3 text-muted">
        Scanned in {duration(summary.elapsedMs)}.
        {summary.protectedCount > 0 && ` ${plural(summary.protectedCount, "item")} left out because they are protected.`}
        {summary.inaccessibleCount > 0 && ` ${plural(summary.inaccessibleCount, "folder")} could not be read.`}
      </p>
      <div className="sticky bottom-0 -mx-1 mt-4 bg-bg px-1 pt-2 pb-1">
        <Panel className="flex items-center justify-between gap-4 px-5 py-3.5" label="Selection">
          <div>
            <strong className="nums text-lg font-semibold">{bytes(total)}</strong> <span className="text-muted">selected in {plural(chosen.length, "group")}</span>
            {kind !== "leftovers" && (
              <label className="mt-1 flex items-center gap-2">
                <Checkbox checked={quarantine} onChange={setKeepCopy} label="Keep a restorable copy in quarantine" />
                Keep a restorable copy in quarantine
              </label>
            )}
          </div>
          <Button variant="primary" disabled={chosen.length === 0} onClick={start}>
            Review plan
          </Button>
        </Panel>
      </div>
      {files && <Files scanId={summary.scanId} group={files} except={except[files.id]} onToggle={(f, on) => toggleFile(files, f, on)} onClose={() => setFiles(null)} />}
    </>
  );
}

const confidence = { high: "Strong evidence", medium: "Some evidence", low: "Little evidence" } as const;

function Group({ g, scanId, checked, left, onToggle, onFiles }: { g: CandidateGroup; scanId: string; checked: boolean; left: number; onToggle: (on: boolean) => void; onFiles?: () => void }) {
  const [open, setOpen] = useState(false);
  const notify = useApp((s) => s.notify);
  const reveal = () => api.reveal(scanId, g.id, 0).catch((e) => notify(message(e)));
  return (
    <li className="px-5 py-4">
      <div className="flex items-center gap-4">
        <Checkbox checked={checked && left > 0 ? "indeterminate" : checked} onChange={onToggle} label={`Select ${g.title}`} disabled={g.blockedReason !== null} />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="font-semibold">{g.title}</span>
            {g.risk === "safe" && <Tag tone="good">Safe</Tag>}
            {g.risk === "recommended" && <Tag>Review first</Tag>}
            {g.confidence && <Tag tone={g.confidence === "high" ? "good" : "plain"}>{confidence[g.confidence]}</Tag>}
          </div>
          <div className={g.blockedReason ? "text-warn" : "text-muted"}>{g.blockedReason ?? g.why}</div>
        </div>
        <div className="nums text-right">
          <div className="font-semibold">{bytes(g.bytes)}</div>
          <div className="text-muted">{plural(g.itemCount, "file")}</div>
        </div>
        <button type="button" aria-expanded={open} aria-label={`Details for ${g.title}`} onClick={() => setOpen(!open)} className="grid size-9 place-items-center rounded-lg hover:bg-sunken">
          <ChevronDown size={18} className={open ? "rotate-180" : ""} />
        </button>
      </div>
      {open && (
        <div className="mt-3 ml-9 rounded-lg bg-sunken p-4">
          <dl className="grid grid-cols-[max-content_minmax(0,1fr)] gap-x-5 gap-y-1.5">
            <dt className="text-muted">What happens</dt>
            <dd>{g.impact}</dd>
            <dt className="text-muted">Location</dt>
            <dd className="selectable break-all">{g.location}</dd>
            {g.owner && (
              <>
                <dt className="text-muted">Belongs to</dt>
                <dd>{g.owner}</dd>
              </>
            )}
            {g.evidence.length > 0 && (
              <>
                <dt className="text-muted">Evidence</dt>
                <dd>{g.evidence.map((e) => <div key={e}>{e}</div>)}</dd>
              </>
            )}
          </dl>
          <div className="mt-3 flex gap-2">
            {onFiles && (
              <Button onClick={onFiles}>
                Choose files{left > 0 && ` (${left} left out)`}
              </Button>
            )}
            <Button variant="quiet" onClick={() => void reveal()}>
              <FolderOpen size={16} /> Show in Explorer
            </Button>
          </div>
        </div>
      )}
    </li>
  );
}

const PAGE = 200;

function Files({ scanId, group, except, onToggle, onClose }: { scanId: string; group: CandidateGroup; except?: Set<number>; onToggle: (f: CandidateItem, on: boolean) => void; onClose: () => void }) {
  const first = useLoad(() => api.items(scanId, group.id, 0, PAGE), group.id).data;
  const [more, setMore] = useState<CandidateItem[]>([]);
  const items = [...(first?.items ?? []), ...more];
  const total = first?.total ?? 0;
  const box = useRef<HTMLDivElement>(null);
  const rows = useVirtualizer({ count: items.length, getScrollElement: () => box.current, estimateSize: () => 52, overscan: 8, initialRect: { width: 600, height: 380 } });
  const load = async () => {
    const page = await api.items(scanId, group.id, items.length, PAGE);
    setMore((m) => [...m, ...page.items]);
  };
  return (
    <Modal wide title={group.title} description={`Clear the box next to any file you want to keep. Showing ${plural(items.length, "file")} of ${total.toLocaleString()}.`} onClose={onClose} footer={
      <>
        {items.length < total && <Button onClick={() => void load()}>Show more</Button>}
        <Button variant="primary" onClick={onClose}>Done</Button>
      </>
    }>
      <div ref={box} className="h-[380px] overflow-y-auto rounded-lg border border-line">
        <div className="relative" style={{ height: rows.getTotalSize() }}>
          {rows.getVirtualItems().map((row) => {
            const f = items[row.index]!;
            const name = f.path.slice(f.path.lastIndexOf("\\") + 1);
            return (
              <div key={f.id} className="absolute inset-x-0 flex h-[52px] items-center gap-3 border-b border-line px-3" style={{ top: row.start }}>
                <Checkbox checked={!except?.has(f.id)} onChange={(on) => onToggle(f, on)} label={`Include ${name}`} />
                <div className="min-w-0 flex-1" title={f.path}>
                  <div className="truncate">{name}</div>
                  <div className="truncate text-xs text-muted">{f.path}</div>
                </div>
                <div className="nums text-right">
                  {bytes(f.bytes)}
                  <div className="text-xs text-muted">{date(f.modifiedMs)}</div>
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </Modal>
  );
}
