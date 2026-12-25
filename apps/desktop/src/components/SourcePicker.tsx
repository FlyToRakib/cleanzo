import { HardDrive, FolderOpen } from "lucide-react";
import { api } from "../lib/api";
import { bytes } from "../lib/format";
import { message, useApp } from "../lib/store";
import { useLoad } from "../lib/useLoad";
import { Button, Panel } from "./ui";

/** Choose a drive, or a folder through the Windows folder picker. */
export function SourcePicker({ onPick }: { onPick: (id: string) => void }) {
  const notify = useApp((s) => s.notify);
  const { data } = useLoad(api.dashboard, "dashboard");
  const pick = async () => {
    try {
      const chosen = await api.pickFolder();
      if (chosen) onPick(chosen[0]);
    } catch (e) {
      notify(message(e));
    }
  };
  return (
    <Panel label="Choose what to scan">
      <ul className="divide-y divide-line">
        {data?.volumes.map((v) => (
          <li key={v.id} className="flex items-center gap-4 px-5 py-4">
            <HardDrive size={22} className="text-muted" />
            <div className="flex-1">
              <div className="font-semibold">
                {v.label || "Local disk"} ({v.mount.slice(0, 2)})
              </div>
              <div className="nums text-muted">{bytes(v.totalBytes - v.freeBytes)} used</div>
            </div>
            <Button variant="primary" onClick={() => onPick(v.id)}>
              Scan drive
            </Button>
          </li>
        ))}
        <li className="flex items-center gap-4 px-5 py-4">
          <FolderOpen size={22} className="text-muted" />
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
