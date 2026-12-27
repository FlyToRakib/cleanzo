import { Copy, FolderOpen } from "lucide-react";
import { useState } from "react";
import { SourcePicker } from "../components/SourcePicker";
import { Button, Checkbox, Empty, Header, Notice, Panel, ScanProgress, Tag } from "../components/ui";
import { api } from "../lib/api";
import type { DuplicateGroup } from "../lib/bindings/DuplicateGroup";
import { bytes, date, plural } from "../lib/format";
import { message, running, useApp } from "../lib/store";
import { useLoad } from "../lib/useLoad";

const PAGE = 50;

export function Duplicates() {
  const { scan, scans, jobs } = useApp();
  const job = running(jobs, "scan:duplicates");
  const id = scans.duplicates;
  return (
    <>
      <Header title="Duplicates" actions={id && !job && <Button onClick={() => useApp.setState((s) => ({ scans: { ...s.scans, duplicates: undefined } }))}>Scan another</Button>}>
        Files over 1 MB with exactly the same content. At least one copy always stays, and it is compared again byte for byte first.
      </Header>
      {job ? <ScanProgress job={job} /> : id ? <Groups key={id} scanId={id} /> : <SourcePicker changes onPick={(r) => void scan("duplicates", [r])} />}
    </>
  );
}

function Groups({ scanId }: { scanId: string }) {
  const { review, notify } = useApp();
  const [pages, setPages] = useState(1);
  const [picked, setPicked] = useState<Record<string, number[]>>({});
  const { data, error } = useLoad(async () => {
    const parts = await Promise.all(Array.from({ length: pages }, (_, i) => api.duplicates(scanId, i * PAGE, PAGE)));
    return { ...parts[0]!, groups: parts.flatMap((p) => p.groups) };
  }, `${scanId}:${pages}`);
  if (error) return <Notice>{error}</Notice>;
  if (!data) return null;
  if (data.groups.length === 0)
    return (
      <Empty icon={<Copy size={26} />} title={data.cancelled ? "Scan stopped" : "No duplicates found"}>
        {data.cancelled ? "Files are only listed after their full content has been compared." : "Every file over 1 MB here is unique."}
      </Empty>
    );
  const set = (g: DuplicateGroup, id: number, on: boolean) =>
    setPicked((p) => ({ ...p, [g.id]: on ? [...(p[g.id] ?? []), id] : (p[g.id] ?? []).filter((x) => x !== id) }));
  const suggest = () =>
    setPicked(Object.fromEntries(data.groups.map((g) => [g.id, g.members.filter((m) => !m.suggestedKeeper && !m.protectedReason).map((m) => m.id)])));
  const chosen = data.groups.filter((g) => (picked[g.id]?.length ?? 0) > 0);
  const total = chosen.reduce((a, g) => a + g.bytesEach * picked[g.id]!.length, 0);
  return (
    <>
      {data.cancelled && <Notice>You stopped this scan, so the list is incomplete.</Notice>}
      <div className="mb-3 flex items-center justify-between">
        <p className="nums text-muted">
          {plural(data.totalGroups, "set")} of duplicates, up to {bytes(data.reclaimable)} to free
        </p>
        <Button variant="quiet" onClick={suggest}>Select all but the oldest copy{data.groups.length < data.totalGroups && " in the sets shown"}</Button>
      </div>
      <div className="space-y-3">
        {data.groups.map((g) => (
          <Panel key={g.id} label={`Duplicate set, ${bytes(g.bytesEach)} each`}>
            <div className="nums flex justify-between border-b border-line px-5 py-2.5">
              <span className="font-semibold">{plural(g.members.length, "copy", "copies")}, {bytes(g.bytesEach)} each</span>
              <span className="text-muted">{bytes(g.reclaimable)} to free</span>
            </div>
            <ul>
              {g.members.map((m) => {
                const on = picked[g.id]?.includes(m.id) ?? false;
                const last = !on && (picked[g.id]?.length ?? 0) >= g.members.length - 1;
                const name = m.path.slice(m.path.lastIndexOf("\\") + 1);
                return (
                  <li key={m.id} className="flex items-center gap-3 px-5 py-2">
                    <Checkbox checked={on} disabled={last || m.protectedReason !== null} onChange={(v) => set(g, m.id, v)} label={`Remove ${m.path}`} />
                    <div className="min-w-0 flex-1" title={m.path}>
                      <div className="truncate">{name}</div>
                      <div className="truncate text-xs text-muted">{m.path}</div>
                    </div>
                    {last ? <Tag tone="good">Stays</Tag> : m.suggestedKeeper && <Tag>Oldest</Tag>}
                    <span className="nums text-muted">{date(m.modifiedMs)}</span>
                    <button type="button" aria-label={`Show ${name} in Explorer`} title="Show in Explorer" onClick={() => api.reveal(scanId, g.id, m.id).catch((e) => notify(message(e)))} className="grid size-9 place-items-center rounded-lg hover:bg-sunken">
                      <FolderOpen size={16} />
                    </button>
                  </li>
                );
              })}
            </ul>
          </Panel>
        ))}
      </div>
      <div className="sticky bottom-0 -mx-1 mt-4 bg-bg px-1 pt-2 pb-1">
        <Panel className="flex items-center justify-between gap-4 px-5 py-3.5" label="Selection">
          <span className="nums"><strong className="text-lg font-semibold">{bytes(total)}</strong> <span className="text-muted">selected</span></span>
          <div className="flex gap-2">
            {data.groups.length < data.totalGroups && <Button onClick={() => setPages(pages + 1)}>Show more</Button>}
            <Button variant="primary" disabled={chosen.length === 0} onClick={() => void review("duplicates", { scanId, action: "recycleBin", selections: chosen.map((g) => ({ groupId: g.id, only: picked[g.id]!, except: [] })) })}>
              Move to Recycle Bin
            </Button>
          </div>
        </Panel>
      </div>
    </>
  );
}
