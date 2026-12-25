import { useVirtualizer } from "@tanstack/react-virtual";
import { FolderOpen } from "lucide-react";
import { useRef, useState } from "react";
import { SourcePicker } from "../components/SourcePicker";
import { Button, Checkbox, Header, Notice, Panel, ScanProgress } from "../components/ui";
import { api } from "../lib/api";
import type { LargeFile } from "../lib/bindings/LargeFile";
import type { SortKey } from "../lib/bindings/SortKey";
import { bytes, date, plural } from "../lib/format";
import { message, running, useApp } from "../lib/store";
import { useLoad } from "../lib/useLoad";

const MB = 1024 ** 2;
const PAGE = 500;
const types: Record<string, string[]> = {
  "All types": [],
  Video: ["mp4", "mkv", "avi", "mov", "wmv", "webm", "m4v"],
  Images: ["jpg", "jpeg", "png", "heic", "tif", "tiff", "psd", "raw", "dng", "cr2", "nef"],
  Archives: ["zip", "rar", "7z", "tar", "gz", "xz", "zst"],
  "Disk images": ["iso", "vhd", "vhdx", "vmdk", "vdi", "img"],
  Installers: ["exe", "msi", "msix", "appx"],
};
const field = "h-9 rounded-lg border border-line bg-surface px-3";

export function LargeFiles() {
  const { scan, scans, jobs } = useApp();
  const job = running(jobs, "scan:analysis");
  const id = scans.analysis;
  return (
    <>
      <Header title="Large Files" actions={id && !job && <Button onClick={() => useApp.setState((s) => ({ scans: { ...s.scans, analysis: undefined } }))}>Scan another</Button>}>
        Your biggest files, largest first. Large does not mean unneeded, so nothing is selected for you.
      </Header>
      {job ? <ScanProgress job={job} /> : id ? <List key={id} scanId={id} /> : <SourcePicker onPick={(r) => void scan("analysis", [r])} />}
    </>
  );
}

function List({ scanId }: { scanId: string }) {
  const { review, notify } = useApp();
  const [min, setMin] = useState(100);
  const [type, setType] = useState("All types");
  const [age, setAge] = useState(0);
  const [sort, setSort] = useState<SortKey>("size");
  const [search, setSearch] = useState("");
  const [picked, setPicked] = useState<Map<number, number>>(new Map());
  const [pages, setPages] = useState(1);
  const query = { scanId, minBytes: min * MB, extensions: types[type] ?? [], olderThanDays: age, sort, search };
  const { data, error } = useLoad(
    async () => {
      const parts = await Promise.all(Array.from({ length: pages }, (_, i) => api.largeFiles({ ...query, offset: i * PAGE, limit: PAGE })));
      return { total: parts[0]!.total, bytes: parts[0]!.bytes, items: parts.flatMap((p) => p.items) };
    },
    JSON.stringify([query, pages]),
  );
  const box = useRef<HTMLDivElement>(null);
  const items = data?.items ?? [];
  const rows = useVirtualizer({ count: items.length, getScrollElement: () => box.current, estimateSize: () => 56, overscan: 10, initialRect: { width: 800, height: 420 } });
  const pick = (f: LargeFile, on: boolean) =>
    setPicked((p) => {
      const next = new Map(p);
      if (on) next.set(f.id, f.bytes);
      else next.delete(f.id);
      return next;
    });
  const total = [...picked.values()].reduce((a, b) => a + b, 0);
  return (
    <>
      {error && <Notice>{error}</Notice>}
      <div className="mb-3 flex flex-wrap gap-2">
        <input className={`${field} min-w-48 flex-1`} placeholder="Search by name" aria-label="Search by name" value={search} onChange={(e) => setSearch(e.target.value)} />
        <select className={field} aria-label="Minimum size" value={min} onChange={(e) => setMin(Number(e.target.value))}>
          {[1, 10, 100, 500, 1024, 5120].map((m) => <option key={m} value={m}>Over {bytes(m * MB)}</option>)}
        </select>
        <select className={field} aria-label="File type" value={type} onChange={(e) => setType(e.target.value)}>
          {Object.keys(types).map((t) => <option key={t}>{t}</option>)}
        </select>
        <select className={field} aria-label="Last changed" value={age} onChange={(e) => setAge(Number(e.target.value))}>
          <option value={0}>Changed any time</option>
          <option value={90}>Over 3 months ago</option>
          <option value={365}>Over a year ago</option>
          <option value={1095}>Over 3 years ago</option>
        </select>
        <select className={field} aria-label="Sort by" value={sort} onChange={(e) => setSort(e.target.value as SortKey)}>
          <option value="size">Largest first</option>
          <option value="modified">Oldest first</option>
          <option value="name">By name</option>
        </select>
      </div>
      <Panel className="overflow-hidden" label="Files">
        <div ref={box} className="h-[max(320px,calc(100vh-380px))] overflow-y-auto">
          <div className="relative" style={{ height: rows.getTotalSize() }}>
            {rows.getVirtualItems().map((row) => {
              const f = items[row.index]!;
              return (
                <div key={f.id} className="absolute inset-x-0 flex h-14 items-center gap-3 border-b border-line px-4" style={{ top: row.start }}>
                  <Checkbox checked={picked.has(f.id)} disabled={f.protectedReason !== null} onChange={(on) => pick(f, on)} label={`Select ${f.name}`} />
                  <div className="min-w-0 flex-1">
                    <div className="truncate font-medium" title={f.name}>{f.name}</div>
                    <div className="truncate text-xs text-muted" title={f.folder}>
                      {f.protectedReason && <span className="text-warn">Protected: {f.protectedReason}. </span>}
                      {f.folder}
                    </div>
                  </div>
                  <span className="nums text-muted">{date(f.modifiedMs)}</span>
                  <span className="nums w-20 text-right font-medium">{bytes(f.bytes)}</span>
                  <button type="button" aria-label={`Show ${f.name} in Explorer`} title="Show in Explorer" onClick={() => api.reveal(scanId, "files", f.id).catch((e) => notify(message(e)))} className="grid size-9 place-items-center rounded-lg hover:bg-sunken">
                    <FolderOpen size={16} />
                  </button>
                </div>
              );
            })}
          </div>
          {data && items.length === 0 && <p className="p-8 text-center text-muted">No files match these filters.</p>}
        </div>
      </Panel>
      <div className="mt-3 flex items-center justify-between gap-4">
        <span className="nums text-muted">
          {data && `${plural(data.total, "file")}, ${bytes(data.bytes)}`}
          {picked.size > 0 && `. ${count(picked.size)} selected, ${bytes(total)}`}
        </span>
        <div className="flex gap-2">
          {data && items.length < data.total && <Button onClick={() => setPages(pages + 1)}>Show more</Button>}
          <Button variant="primary" disabled={picked.size === 0} onClick={() => void review("analysis", { scanId, action: "recycleBin", selections: [{ groupId: "files", only: [...picked.keys()], except: [] }] })}>
            Move to Recycle Bin
          </Button>
        </div>
      </div>
    </>
  );
}

const count = (n: number) => n.toLocaleString();
