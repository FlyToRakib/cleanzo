import { FolderOpen, FolderSearch, HardDrive } from "lucide-react";
import { useState } from "react";
import { api } from "../lib/api";
import type { SavedScan } from "../lib/bindings/SavedScan";
import { ago, bytes } from "../lib/format";
import { message, useApp } from "../lib/store";
import { useLoad } from "../lib/useLoad";
import { Button, Panel } from "./ui";

interface Props {
  onPick: (id: string) => void;
  /** Offer results kept from earlier scans. */
  saved?: boolean;
  onOpen?: (scanId: string) => void;
  /** The scan leads to removing files, which some drive types cannot do safely. */
  changes?: boolean;
}

/** Choose a drive, or a folder through the Windows folder picker. */
export function SourcePicker({ onPick, saved, onOpen, changes }: Props) {
  const notify = useApp((s) => s.notify);
  const { data } = useLoad(api.dashboard, "dashboard");
  const scans = useLoad(async () => (saved ? api.savedScans() : []), "saved").data;
  const [now] = useState(() => Date.now());
  const pick = async () => {
    try {
      const chosen = await api.pickFolder();
      if (chosen) onPick(chosen[0]);
    } catch (e) {
      notify(message(e));
    }
  };
  if (!data || !scans) return null;
  const of = (mount: string) => scans.find((s) => s.connected && s.root.toLowerCase() === mount.toLowerCase());
  const others = scans.filter((s) => !data.volumes.some((v) => of(v.mount) === s));
  const when = (s: SavedScan) => `Scanned ${ago(s.finishedMs, now)}`;
  return (
    <Panel label="Choose what to scan">
      <ul className="divide-y divide-line">
        {data.volumes.map((v) => {
          const last = of(v.mount);
          return (
            <li key={v.id} className="flex items-center gap-4 px-5 py-4">
              <HardDrive size={22} className="shrink-0 text-muted" />
              <div className="flex-1">
                <div className="font-semibold">
                  {v.label || "Local disk"} ({v.mount.slice(0, 2)})
                </div>
                <div className="nums text-muted">
                  {bytes(v.totalBytes - v.freeBytes)} used{last && `. ${when(last)}`}
                  {!v.supportsCleanup && `. ${changes ? "Not available" : "View only"}, because this drive uses ${v.fileSystem}`}
                </div>
              </div>
              {last && (
                <Button variant="primary" onClick={() => onOpen?.(last.id)}>
                  Open last scan
                </Button>
              )}
              <Button variant={last ? "secondary" : "primary"} disabled={changes && !v.supportsCleanup} onClick={() => onPick(v.id)}>
                {last ? "Scan again" : "Scan drive"}
              </Button>
            </li>
          );
        })}
        {others.map((s) => (
          <li key={s.id} className="flex items-center gap-4 px-5 py-4">
            <FolderSearch size={22} className="shrink-0 text-muted" />
            <div className="min-w-0 flex-1">
              <div className="truncate font-semibold" title={s.root}>{s.root}</div>
              <div className="nums text-muted">
                {bytes(s.bytes)}. {when(s)}
                {!s.connected && ". This drive or folder is not available now"}
              </div>
            </div>
            <Button variant="primary" onClick={() => onOpen?.(s.id)}>Open last scan</Button>
            {s.connected && <Button onClick={() => onPick(s.id)}>Scan again</Button>}
          </li>
        ))}
        <li className="flex items-center gap-4 px-5 py-4">
          <FolderOpen size={22} className="shrink-0 text-muted" />
          <div className="flex-1">
            <div className="font-semibold">One folder</div>
            <div className="text-muted">Faster when you know where to look</div>
          </div>
          <Button onClick={() => void pick()}>Choose folder</Button>
        </li>
      </ul>
    </Panel>
  );
}
