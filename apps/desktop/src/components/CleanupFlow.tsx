import type { Action } from "../lib/bindings/Action";
import type { CleanupReport } from "../lib/bindings/CleanupReport";
import { api } from "../lib/api";
import { bytes, count, plural } from "../lib/format";
import { running, useApp } from "../lib/store";
import { Button, Modal, Progress } from "./ui";

const text: Record<Action, { title: string; button: string; effect: string; done: string }> = {
  deletePermanently: { title: "Delete these files?", button: "Delete permanently", effect: "This cannot be undone. The space becomes free right away.", done: "Deleted" },
  quarantine: { title: "Move these to quarantine?", button: "Move to quarantine", effect: "You can restore them from Quarantine. The space becomes free only after you delete them there.", done: "Moved to quarantine" },
  recycleBin: { title: "Move these to the Recycle Bin?", button: "Move to Recycle Bin", effect: "You can restore them from the Recycle Bin. The space becomes free only after you empty it.", done: "Moved to the Recycle Bin" },
};

export function CleanupFlow() {
  const { flow, approve, closeFlow, closing, jobs } = useApp();
  if (!flow) return null;
  if (flow.stage === "planning") return <Modal title="Checking your selection" description="Cleanzo is checking every item against its safety rules." onClose={closeFlow} />;
  if (flow.stage === "error")
    return <Modal title="Nothing more was changed" description={flow.message} onClose={closeFlow} footer={<Button onClick={closeFlow}>Close</Button>} />;
  if (flow.stage === "review") {
    const { plan } = flow;
    const t = text[plan.action];
    return (
      <Modal
        wide
        title={t.title}
        description={`${plural(plan.itemCount, "item")}, about ${bytes(plan.bytes)}. ${t.effect}`}
        onClose={closeFlow}
        footer={
          <>
            <Button onClick={closeFlow}>Cancel</Button>
            <Button variant={plan.action === "deletePermanently" ? "danger" : "primary"} onClick={() => void approve()}>
              {t.button}
            </Button>
          </>
        }
      >
        {plan.paths.length > 0 && (
          <ul aria-label="Files" className="mb-3 max-h-64 divide-y divide-line overflow-y-auto rounded-lg border border-line">
            {plan.paths.map((p) => (
              <li key={p} className="px-4 py-2" title={p}>
                <div className="truncate font-medium">{p.slice(p.lastIndexOf("\\") + 1)}</div>
                <div className="truncate text-xs text-muted">{p.slice(0, p.lastIndexOf("\\"))}</div>
              </li>
            ))}
            {plan.itemCount > plan.paths.length && <li className="px-4 py-2 text-muted">and {plural(plan.itemCount - plan.paths.length, "more file", "more files")}</li>}
          </ul>
        )}
        <ul className="divide-y divide-line rounded-lg border border-line">
          {plan.groups.map((g, i) => (
            <li key={i} className="flex justify-between gap-4 px-4 py-2.5">
              <span>{g.title}</span>
              <span className="nums text-muted">
                {plural(g.itemCount, "item")}, {bytes(g.bytes)}
              </span>
            </li>
          ))}
        </ul>
        <p className="mt-3 text-muted">
          Each item is checked again right before the change. Anything open, changed or protected is skipped.
          {plan.rejectedCount > 0 && ` ${plural(plan.rejectedCount, "protected item")} already left out.`}
        </p>
      </Modal>
    );
  }
  if (flow.stage === "running") {
    const job = running(jobs, "cleanup");
    return (
      <Modal
        title={job?.phase ?? "Starting"}
        description={job?.total ? `${count(job.items)} of ${count(job.total)} items` : "Preparing"}
        footer={
          <Button disabled={!job} onClick={() => job && void api.cancel(job.jobId)}>
            Stop
          </Button>
        }
      >
        <Progress value={job?.total ? job.items / job.total : null} />
        {closing && <p role="alert" className="mt-3 text-warn">Cleanzo is still working. Stop it or wait until it is done, then close the window.</p>}
      </Modal>
    );
  }
  return <Report report={flow.report} onClose={closeFlow} />;
}

function Report({ report, onClose }: { report: CleanupReport; onClose: () => void }) {
  const go = useApp((s) => s.go);
  const change = report.freeAfter - report.freeBefore;
  const left = report.skippedCount + report.failedCount;
  const rows: [string, string][] = [
    [text[report.action].done, `${plural(report.removedCount, "item")}, ${bytes(report.removedBytes)}`],
    ["Change in free space", `${change > 0 ? "+" : ""}${bytes(change)}`],
    ["Skipped", count(report.skippedCount)],
    ["Failed", count(report.failedCount)],
  ];
  return (
    <Modal
      wide
      title={report.cancelled ? "Stopped" : report.removedCount > 0 ? "Done" : "Nothing was changed"}
      description={
        left === 0 ? "Every item was handled." : `${plural(left, "item")} left in place. That is normal when apps are open or files have changed.`
      }
      onClose={onClose}
      footer={
        <>
          {report.action === "quarantine" && report.removedCount > 0 && (
            <Button
              onClick={() => {
                onClose();
                go("quarantine");
              }}
            >
              Open quarantine
            </Button>
          )}
          <Button variant="primary" onClick={onClose}>
            Close
          </Button>
        </>
      }
    >
      <dl className="divide-y divide-line rounded-lg border border-line">
        {rows.map(([k, v]) => (
          <div key={k} className="flex justify-between gap-4 px-4 py-2.5">
            <dt className="text-muted">{k}</dt>
            <dd className="nums font-medium">{v}</dd>
          </div>
        ))}
      </dl>
      {report.reasons.length > 0 && (
        <>
          <h3 className="mt-5 mb-2 font-semibold">Why items were left in place</h3>
          <ul className="space-y-2">
            {report.reasons.map((r) => (
              <li key={r.reason}>
                {r.reason} <span className="nums text-muted">({count(r.count)})</span>
                <div className="selectable truncate text-xs text-muted" title={r.example}>
                  {r.example}
                </div>
              </li>
            ))}
          </ul>
        </>
      )}
      <p className="mt-4 text-xs text-muted">Free space can also change because other programs are using the drive.</p>
    </Modal>
  );
}
