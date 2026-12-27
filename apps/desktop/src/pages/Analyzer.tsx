import { ChevronRight, FolderOpen } from "lucide-react";
import { useState } from "react";
import { AnalysisPage } from "../components/AnalysisPage";
import { Treemap } from "../components/Treemap";
import { Button, Notice, Panel } from "../components/ui";
import { api } from "../lib/api";
import { ago, bytes, change, count, duration, plural } from "../lib/format";
import { message, useApp } from "../lib/store";
import { useLoad } from "../lib/useLoad";

export function Analyzer() {
  const go = useApp((s) => s.go);
  return (
    <AnalysisPage title="Storage Analyzer" intro="See which folders hold the most data. This view never changes anything." actions={<Button onClick={() => go("large")}>Largest files</Button>}>
      {(id) => <Map key={id} scanId={id} />}
    </AnalysisPage>
  );
}

const ROWS = 100;

function Map({ scanId }: { scanId: string }) {
  const notify = useApp((s) => s.notify);
  const [folder, setFolder] = useState(0);
  const [byGrowth, setByGrowth] = useState(false);
  const [now] = useState(() => Date.now());
  const summary = useLoad(() => api.analysis(scanId), scanId).data;
  const { data: view, error } = useLoad(() => api.folder(scanId, folder), `${scanId}:${folder}`, true);
  if (error) return <Notice>{error}</Notice>;
  if (!summary || !view) return null;
  const sized = view.children.filter((c) => c.bytes > 0);
  const compared = summary.previousMs !== null && view.node.change !== null;
  const rows = compared && byGrowth ? [...sized].sort((a, b) => (b.change ?? 0) - (a.change ?? 0)) : sized;
  const shown = rows.slice(0, ROWS);
  const hidden = view.node.bytes - view.ownFileBytes - shown.reduce((a, c) => a + c.bytes, 0);
  const share = (n: number) => (view.node.bytes > 0 ? n / view.node.bytes : 0);
  const reveal = (id: number) => api.reveal(scanId, "folders", id).catch((e) => notify(message(e)));
  const top = summary.types[0]?.bytes ?? 1;
  return (
    <>
      {summary.cancelled && <Notice>You stopped this scan, so sizes are incomplete.</Notice>}
      <nav aria-label="Folder path" className="mb-3 flex flex-wrap items-center gap-1">
        {[...view.breadcrumbs, view.node].map((b, i, all) => (
          <span key={b.id} className="flex items-center gap-1">
            {i > 0 && <ChevronRight size={15} className="text-muted" />}
            <button type="button" disabled={i === all.length - 1} onClick={() => setFolder(b.id)} className="rounded px-1 font-medium enabled:text-accent enabled:hover:underline">
              {b.name}
            </button>
          </span>
        ))}
        <span className="nums ml-auto text-muted">
          {bytes(view.node.bytes)} in {plural(view.node.files, "file")}
        </span>
      </nav>
      <Treemap
        tiles={[
          ...sized.map((c) => ({ key: String(c.id), name: c.name, bytes: c.bytes, onOpen: c.hasChildren ? () => setFolder(c.id) : undefined })),
          { key: "own", name: "Files in this folder", bytes: view.ownFileBytes },
        ].sort((a, b) => b.bytes - a.bytes)}
      />
      <div className="mt-5 grid grid-cols-[minmax(0,2fr)_minmax(0,1fr)] items-start gap-5">
        <Panel className="overflow-hidden" label="Folders">
          {compared && (
            <div className="nums flex items-center justify-between gap-4 border-b border-line px-4 py-2.5">
              <span>
                <strong className="font-semibold">{change(view.node.change!)}</strong> <span className="text-muted">since the scan {ago(summary.previousMs!, now)}</span>
              </span>
              <Button variant="quiet" aria-pressed={byGrowth} onClick={() => setByGrowth(!byGrowth)}>
                {byGrowth ? "Largest first" : "Grew most first"}
              </Button>
            </div>
          )}
          <table className="w-full">
            <thead className="border-b border-line text-left text-muted">
              <tr>
                <th className="w-full px-4 py-2.5 font-medium">Folder</th>
                <th className="px-2 py-2.5 text-right font-medium">Files</th>
                {compared && <th className="px-2 py-2.5 text-right font-medium">Change</th>}
                <th className="px-2 py-2.5 text-right font-medium">Size</th>
                <th className="min-w-12" />
              </tr>
            </thead>
            <tbody>
              {shown.map((c) => (
                <tr key={c.id} className="border-b border-line last:border-0">
                  <td className="max-w-0 px-4 py-2">
                    <button type="button" disabled={!c.hasChildren} onClick={() => setFolder(c.id)} className="block max-w-full truncate font-medium enabled:hover:underline">
                      {c.name}
                    </button>
                    <div className="mt-1 h-1 rounded-full bg-sunken">
                      <div className="h-full rounded-full bg-used" style={{ width: `${share(c.bytes) * 100}%` }} />
                    </div>
                  </td>
                  <td className="nums px-2 text-right text-muted">{count(c.files)}</td>
                  {compared && <td className="nums px-2 text-right whitespace-nowrap text-muted">{c.change === null ? "" : change(c.change)}</td>}
                  <td className="nums px-2 text-right whitespace-nowrap">{bytes(c.bytes)}</td>
                  <td>
                    <button type="button" aria-label={`Show ${c.name} in Explorer`} title="Show in Explorer" onClick={() => void reveal(c.id)} className="grid size-9 place-items-center rounded-lg hover:bg-sunken">
                      <FolderOpen size={16} />
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          {hidden > 0 && rows.length >= ROWS && <p className="nums border-t border-line px-4 py-2.5 text-muted">Other folders here hold {bytes(hidden)}.</p>}
          {rows.length === 0 && <p className="p-5 text-muted">No folders with files in here.</p>}
        </Panel>
        <Panel className="p-5" label="File types">
          <h2 className="mb-3 font-semibold">File types in {summary.root}</h2>
          <ul className="space-y-2.5">
            {summary.types.map((t) => (
              <li key={t.name}>
                <div className="flex justify-between gap-3">
                  <span>{t.name}</span>
                  <span className="nums text-muted">{bytes(t.bytes)}</span>
                </div>
                <div className="mt-1 h-1.5 rounded-full bg-sunken">
                  <div className="h-full rounded-full bg-used" style={{ width: `${(t.bytes / top) * 100}%` }} />
                </div>
              </li>
            ))}
          </ul>
          <dl className="nums mt-5 grid grid-cols-[1fr_auto] gap-y-1 border-t border-line pt-4 text-muted">
            <dt>Space taken on disk</dt>
            <dd>{bytes(summary.allocated)}</dd>
            <dt>Shared by hard links, counted once</dt>
            <dd>{bytes(summary.hardLinkBytes)}</dd>
            <dt>Online-only cloud files, not counted</dt>
            <dd>{count(summary.cloudOnly)}</dd>
            <dt>Links not followed</dt>
            <dd>{count(summary.linksSkipped)}</dd>
            <dt>Folders Windows did not let us read</dt>
            <dd>{count(summary.inaccessible)}</dd>
            <dt>Scan time</dt>
            <dd>{duration(summary.elapsedMs)}</dd>
          </dl>
        </Panel>
      </div>
    </>
  );
}
