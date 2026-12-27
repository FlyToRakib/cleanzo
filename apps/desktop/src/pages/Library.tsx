import { useVirtualizer } from "@tanstack/react-virtual";
import { Archive, History, Trash2 } from "lucide-react";
import { useRef, useState } from "react";
import { Button, Checkbox, Empty, Header, Modal, Notice, Panel, Switch, Tag } from "../components/ui";
import { api } from "../lib/api";
import type { Settings } from "../lib/bindings/Settings";
import type { Theme } from "../lib/bindings/Theme";
import { bytes, date, dateTime, plural } from "../lib/format";
import { message, useApp } from "../lib/store";
import { useLoad } from "../lib/useLoad";

export function Health() {
  const notify = useApp((s) => s.notify);
  const { data } = useLoad(api.diskHealth, "health");
  const open = (t: "optimizeDrives" | "storageSense" | "installedApps") => api.openTool(t).catch((e) => notify(message(e)));
  return (
    <>
      <Header title="Disk Health">What your drives report to Windows. Many drives share details only with administrators, so a missing answer is normal.</Header>
      <Panel label="Drives">
        <ul className="divide-y divide-line">
          {data?.map((d, i) => (
            <li key={i} className="flex items-center justify-between gap-4 px-5 py-4">
              <div>
                <div className="font-semibold">{d.name}</div>
                <div className="nums text-muted">{d.mediaType}, {d.busType}, {bytes(d.sizeBytes)}</div>
              </div>
              <Tag tone={d.health.startsWith("Drive predicts") ? "warn" : "plain"}>{d.health}</Tag>
            </li>
          ))}
          {data?.length === 0 && <li className="p-5 text-muted">Windows did not report any drives.</li>}
        </ul>
      </Panel>
      <h2 className="mt-7 mb-3 text-lg font-semibold">Windows tools</h2>
      <Panel label="Windows tools">
        <ul className="divide-y divide-line">
          {([
            ["optimizeDrives", "Optimize Drives", "Windows chooses the right method for each drive type"],
            ["storageSense", "Storage Sense", "Cleans up update files and other Windows-managed data"],
            ["installedApps", "Installed apps", "Uninstall apps you no longer use"],
          ] as const).map(([t, name, detail]) => (
            <li key={t} className="flex items-center justify-between gap-4 px-5 py-3.5">
              <div>
                <div className="font-medium">{name}</div>
                <div className="text-muted">{detail}</div>
              </div>
              <Button onClick={() => void open(t)}>Open</Button>
            </li>
          ))}
        </ul>
      </Panel>
    </>
  );
}

export function Quarantine() {
  const { touch, notify } = useApp();
  const { data, error } = useLoad(api.quarantine, "quarantine");
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [confirm, setConfirm] = useState(false);
  const [busy, setBusy] = useState(false);
  const [now] = useState(() => Date.now());
  const items = data ?? [];
  const chosen = items.filter((i) => picked.has(i.id));
  const restorable = chosen.filter((i) => i.state === "held");
  const box = useRef<HTMLDivElement>(null);
  // Caches can put many thousands of files here.
  const rows = useVirtualizer({ count: items.length, getScrollElement: () => box.current, estimateSize: () => 60, overscan: 8, initialRect: { width: 800, height: 480 } });
  const expired = items.filter((i) => i.expiresMs < now);
  const run = async (act: (ids: string[]) => ReturnType<typeof api.restore>, list: typeof items, done: string) => {
    setBusy(true);
    setConfirm(false);
    try {
      const failed = await act(list.map((c) => c.id));
      if (failed.length === 0) notify(`${plural(list.length, "item")} ${done}.`, "good");
      else notify(`${plural(list.length - failed.length, "item")} ${done}. ${plural(failed.length, "item")} stayed in quarantine: ${failed[0]!.reason}`);
      setPicked(new Set());
    } catch (e) {
      notify(message(e));
    }
    setBusy(false);
    touch();
  };
  return (
    <>
      <Header title="Quarantine">Items you moved here can go back to where they came from. They still use disk space until you delete them.</Header>
      {error && <Notice>{error}</Notice>}
      {expired.length > 0 && (
        <Notice>
          {plural(expired.length, "item")} passed the suggested keeping time. Nothing is deleted until you say so.{" "}
          <button type="button" className="font-semibold underline" onClick={() => setPicked(new Set(expired.map((e) => e.id)))}>Select them</button>
        </Notice>
      )}
      {data && items.length === 0 ? (
        <Empty icon={<Archive size={26} />} title="Quarantine is empty">App leftovers go here when you clean them.</Empty>
      ) : (
        <Panel className="overflow-hidden" label="Quarantined items">
          <div className="nums flex items-center gap-4 border-b border-line px-5 py-2.5 text-muted">
            <Checkbox
              label="Select everything in quarantine"
              checked={chosen.length === 0 ? false : chosen.length === items.length ? true : "indeterminate"}
              onChange={() => setPicked(chosen.length === items.length ? new Set() : new Set(items.map((i) => i.id)))}
            />
            {chosen.length > 0 ? `${plural(chosen.length, "item")} selected, ${bytes(chosen.reduce((a, c) => a + c.bytes, 0))}` : `${plural(items.length, "item")}, ${bytes(items.reduce((a, c) => a + c.bytes, 0))}`}
          </div>
          <div ref={box} className="max-h-[max(300px,calc(100vh-340px))] overflow-y-auto">
          <ul className="relative" style={{ height: rows.getTotalSize() }}>
            {rows.getVirtualItems().map((row) => {
              const i = items[row.index]!;
              return (
              <li key={i.id} className="absolute inset-x-0 flex h-[60px] items-center gap-4 border-b border-line px-5" style={{ top: row.start }}>
                <Checkbox checked={picked.has(i.id)} label={`Select ${i.originalPath}`} onChange={(on) => setPicked((p) => {
                  const next = new Set(p);
                  if (on) next.add(i.id);
                  else next.delete(i.id);
                  return next;
                })} />
                <div className="min-w-0 flex-1">
                  <div className="truncate font-medium">{i.reason}</div>
                  <div className="selectable truncate text-xs text-muted" title={i.originalPath}>{i.originalPath}</div>
                </div>
                {i.state === "missing" ? <Tag tone="warn">Missing from disk</Tag> : <span className="text-muted">Keep until {date(i.expiresMs)}</span>}
                <span className="nums w-20 text-right font-medium">{bytes(i.bytes)}</span>
              </li>
              );
            })}
          </ul>
          </div>
        </Panel>
      )}
      {items.length > 0 && (
        <div className="mt-4 flex justify-end gap-2">
          <Button disabled={chosen.length === 0 || busy} onClick={() => setConfirm(true)}>Delete permanently</Button>
          <Button variant="primary" disabled={restorable.length === 0 || busy} onClick={() => void run(api.restore, restorable, "restored")}>{busy ? "Working" : "Restore"}</Button>
        </div>
      )}
      {confirm && (
        <Modal title="Delete these for good?" description={`${plural(chosen.length, "item")}, ${bytes(chosen.reduce((a, c) => a + c.bytes, 0))}. This cannot be undone.`} onClose={() => setConfirm(false)} footer={
          <>
            <Button onClick={() => setConfirm(false)}>Cancel</Button>
            <Button variant="danger" onClick={() => void run(api.purge, chosen, "deleted")}>Delete permanently</Button>
          </>
        } />
      )}
    </>
  );
}

export function Activity() {
  const { data, error } = useLoad(api.history, "history");
  return (
    <>
      <Header title="Activity">Everything Cleanzo changed on this PC. This list stays on your device.</Header>
      {error && <Notice>{error}</Notice>}
      {data?.length === 0 ? (
        <Empty icon={<History size={26} />} title="No activity yet">Cleanups you approve are listed here.</Empty>
      ) : (
        <Panel label="Activity">
          <ul className="divide-y divide-line">
            {data?.map((h) => (
              <li key={h.id} className="flex items-center justify-between gap-6 px-5 py-3.5">
                <div className="min-w-0">
                  <div className="font-medium">{h.title}</div>
                  <div className="truncate text-muted">{h.detail}</div>
                </div>
                <div className="nums shrink-0 text-right">
                  <div>
                    <span className="font-medium">{bytes(h.removedBytes)}</span> <span className="text-muted">in {plural(h.removedCount, "item")}{h.skippedCount > 0 && `, ${plural(h.skippedCount, "item")} left`}</span>
                  </div>
                  <div className="text-muted">{dateTime(h.atMs)}</div>
                </div>
              </li>
            ))}
          </ul>
        </Panel>
      )}
    </>
  );
}

const field = "h-9 rounded-lg border border-line bg-surface px-3";

export function SettingsPage() {
  const { touch, notify, setTheme } = useApp();
  const { data: s } = useLoad(api.settings, "settings");
  const { data: exclusions } = useLoad(api.exclusions, "exclusions");
  const scans = useLoad(api.savedScans, "saved").data ?? [];
  const version = useLoad(api.dashboard, "dashboard").data?.appVersion;
  if (!s) return <Header title="Settings" />;
  const act = (work: Promise<unknown>) => work.then(touch, (e) => notify(message(e)));
  const forget = () =>
    void act(
      api.deleteScans().then(() => {
        useApp.setState((st) => ({ scans: { ...st.scans, analysis: undefined } }));
        notify("Saved scans deleted.", "good");
      }),
    );
  const save = (change: Partial<Settings>) => {
    if (change.theme) setTheme(change.theme);
    void act(api.saveSettings({ ...s, ...change }));
  };
  const pick = (key: "tempAgeDays" | "quarantineDays" | "quarantineCapMb" | "historyDays", label: string, values: number[], show: (n: number) => string) => (
    <select className={field} aria-label={label} value={s[key]} onChange={(e) => save({ [key]: Number(e.target.value) })}>
      {[...new Set([...values, s[key]])].sort((a, b) => a - b).map((v) => <option key={v} value={v}>{show(v)}</option>)}
    </select>
  );
  const days = (n: number) => plural(n, "day");
  const row = (title: string, detail: string, control: React.ReactNode) => (
    <li className="flex items-center justify-between gap-6 px-5 py-4">
      <div className="max-w-[60ch]">
        <div className="font-medium">{title}</div>
        <div className="text-muted">{detail}</div>
      </div>
      {control}
    </li>
  );
  return (
    <>
      <Header title="Settings" />
      <Panel label="General">
        <ul className="divide-y divide-line">
          {row("Appearance", "Follow Windows, or choose one.", (
            <select className={field} aria-label="Appearance" value={s.theme} onChange={(e) => save({ theme: e.target.value as Theme })}>
              <option value="system">Same as Windows</option>
              <option value="light">Light</option>
              <option value="dark">Dark</option>
            </select>
          ))}
          {row("Temporary files must be idle for", "Seven days is the shortest allowed, so work in progress stays untouched.", pick("tempAgeDays", "Idle time for temporary files", [7, 14, 30, 60, 90], days))}
          {row("Keep caches in quarantine", "Start with a restorable copy selected in Smart Clean and Deep Clean. It frees no space until you delete it.", <Switch label="Keep caches in quarantine" checked={s.keepCacheInQuarantine} onChange={(v) => save({ keepCacheInQuarantine: v })} />)}
          {row("Suggested quarantine time", "After this, Cleanzo asks. It never deletes quarantined items by itself.", pick("quarantineDays", "Quarantine time", [3, 7, 14, 30, 90], days))}
          {row("Quarantine size limit", "When it is full, new items are skipped, never deleted instead.", pick("quarantineCapMb", "Quarantine size limit", [512, 1024, 2048, 5120, 10240, 20480], (n) => bytes(n * 1024 ** 2)))}
        </ul>
      </Panel>
      <div className="mt-7 mb-3 flex items-center justify-between">
        <h2 className="text-lg font-semibold">Folders Cleanzo never cleans</h2>
        <Button onClick={() => void act(api.pickExclusion())}>Add folder</Button>
      </div>
      <Panel label="Excluded folders">
        {exclusions?.length ? (
          <ul className="divide-y divide-line">
            {exclusions.map((e) => (
              <li key={e.id} className="flex items-center justify-between gap-4 px-5 py-2.5">
                <span className="selectable truncate" title={e.path}>{e.path}</span>
                <button type="button" aria-label={`Remove ${e.path} from the list`} onClick={() => void act(api.removeExclusion(e.id))} className="grid size-9 shrink-0 place-items-center rounded-lg hover:bg-sunken">
                  <Trash2 size={16} />
                </button>
              </li>
            ))}
          </ul>
        ) : (
          <p className="p-5 text-muted">None added. Windows, your personal folders and saved passwords are always protected.</p>
        )}
      </Panel>
      <h2 className="mt-7 mb-3 text-lg font-semibold">Privacy</h2>
      <Panel label="Privacy">
        <ul className="divide-y divide-line">
          {row("Keep Storage Analyzer scans", "Opens your last scan right away and shows what grew. Scans hold file and folder names and stay on this PC. Turning this off deletes them.", <Switch label="Keep Storage Analyzer scans" checked={s.keepScans} onChange={(v) => save({ keepScans: v })} />)}
          {row("Saved scans", scans.length > 0 ? `${plural(scans.length, "scan")}, using ${bytes(scans.reduce((a, x) => a + x.storedBytes, 0))}` : "None", <Button disabled={scans.length === 0} onClick={forget}>Delete</Button>)}
          {row("Keep activity for", "Older entries are removed when Cleanzo starts.", pick("historyDays", "Activity time", [7, 30, 90, 180, 365], days))}
          {row("Clear activity", "Removes the activity list and file names in the finished safety log. Quarantine is not affected.", <Button onClick={() => void act(api.clearHistory())}>Clear</Button>)}
        </ul>
      </Panel>
      <p className="mt-6 text-muted">Cleanzo {version}. Works offline, with no account and no tracking.</p>
    </>
  );
}
