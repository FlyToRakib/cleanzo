import { type ReactNode, useEffect, useState } from "react";
import { api } from "../lib/api";
import { ago, plural } from "../lib/format";
import { message, running, useApp } from "../lib/store";
import { useLoad } from "../lib/useLoad";
import { SourcePicker } from "./SourcePicker";
import { Button, Header, RescanProgress, ScanProgress } from "./ui";

const OLD_MS = 7 * 86_400_000;

/** Storage Analyzer and Large Files share one scan, which also survives a restart. */
export function AnalysisPage({ title, intro, actions, children }: { title: string; intro: string; actions?: ReactNode; children: (scanId: string) => ReactNode }) {
  const { scan, scans, jobs, notify } = useApp();
  const id = scans.analysis;
  const job = running(jobs, "scan:analysis");
  const [picking, setPicking] = useState(false);
  // Until the saved scans were looked at, show neither the picker nor a result.
  const [looked, setLooked] = useState(false);

  const show = async (saved: string) => {
    try {
      const scanId = await api.openScan(saved);
      useApp.setState((s) => ({ scans: { ...s.scans, analysis: scanId } }));
      setPicking(false);
    } catch (e) {
      notify(message(e));
      useApp.getState().touch();
    }
  };
  useEffect(() => {
    if (id || looked) return;
    let live = true;
    void (async () => {
      const last = (await api.savedScans().catch(() => [])).find((s) => s.connected);
      if (live && last && !useApp.getState().scans.analysis) await show(last.id);
      if (live) setLooked(true);
    })();
    return () => {
      live = false;
    };
    // Runs once per visit. `show` only uses stable functions.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const start = (root: string) => {
    setPicking(false);
    void scan("analysis", [root]);
  };
  const result = id && !picking;
  return (
    <>
      <Header
        title={title}
        actions={
          !job && id && (
            <>
              {result && actions}
              <Button onClick={() => setPicking(!picking)}>{picking ? "Back to results" : "Other drive or folder"}</Button>
              {result && <Button onClick={() => start(id)}>Scan again</Button>}
            </>
          )
        }
      >
        {intro}
      </Header>
      {job && (result ? <RescanProgress job={job} /> : <ScanProgress job={job} />)}
      {result ? (
        <>
          <Freshness key={`age-${id}`} scanId={id} />
          {children(id)}
        </>
      ) : (
        !job && (looked || picking) && <SourcePicker saved onPick={start} onOpen={(s) => void show(s)} />
      )}
    </>
  );
}

function Freshness({ scanId }: { scanId: string }) {
  const [now] = useState(() => Date.now());
  const s = useLoad(() => api.analysis(scanId), scanId).data;
  if (!s) return null;
  const stale = s.cleanedSince ? "Files changed through Cleanzo since then, so some sizes are out of date." : now - s.finishedMs > OLD_MS ? "Sizes may have changed since then." : "";
  return (
    <p className="nums -mt-3 mb-4 text-muted">
      {s.root}, scanned {ago(s.finishedMs, now)}, {plural(s.files, "file")}. {stale && <span className="text-warn">{stale}</span>}
    </p>
  );
}
