import { X } from "lucide-react";
import { Checkbox as RCheckbox, Dialog, Switch as RSwitch } from "radix-ui";
import type { ButtonHTMLAttributes, ReactNode } from "react";
import type { JobProgress } from "../lib/bindings/JobProgress";
import { api } from "../lib/api";
import { bytes, count } from "../lib/format";

type Variant = "primary" | "secondary" | "quiet" | "danger";
const variants: Record<Variant, string> = {
  primary: "bg-accent text-accent-ink hover:opacity-90",
  secondary: "border border-line bg-surface hover:bg-sunken",
  quiet: "text-accent hover:bg-accent-soft",
  danger: "bg-danger text-surface hover:opacity-90",
};

export function Button({ variant = "secondary", className = "", ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant }) {
  return (
    <button
      type="button"
      className={`inline-flex min-h-9 shrink-0 items-center justify-center gap-2 rounded-lg px-4 font-medium transition-colors disabled:opacity-45 ${variants[variant]} ${className}`}
      {...rest}
    />
  );
}

export function Header({ title, children, actions }: { title: string; children?: ReactNode; actions?: ReactNode }) {
  return (
    <header className="mb-6 flex flex-wrap items-start justify-between gap-x-6 gap-y-3">
      <div className="max-w-[62ch] min-w-[320px] flex-1">
        <h1 className="text-[26px] leading-tight font-semibold tracking-tight">{title}</h1>
        {children && <p className="mt-1.5 text-muted">{children}</p>}
      </div>
      {actions && <div className="flex shrink-0 gap-2">{actions}</div>}
    </header>
  );
}

export function Panel({ children, className = "", label }: { children: ReactNode; className?: string; label?: string }) {
  return (
    <section aria-label={label} className={`rounded-xl border border-line bg-surface ${className}`}>
      {children}
    </section>
  );
}

export function Tag({ tone = "plain", children }: { tone?: "plain" | "good" | "warn"; children: ReactNode }) {
  const tones = { plain: "bg-sunken text-muted", good: "bg-accent-soft text-accent", warn: "bg-warn-soft text-warn" };
  return <span className={`inline-block rounded-md px-2 py-0.5 text-xs font-medium whitespace-nowrap ${tones[tone]}`}>{children}</span>;
}

export function Checkbox({ checked, onChange, label, disabled }: { checked: boolean | "indeterminate"; onChange: (v: boolean) => void; label: string; disabled?: boolean }) {
  return (
    <RCheckbox.Root
      checked={checked}
      disabled={disabled}
      aria-label={label}
      onCheckedChange={(v) => onChange(v === true)}
      className="grid size-5 shrink-0 place-items-center rounded-[5px] border border-muted bg-surface disabled:opacity-35 data-[state=checked]:border-accent data-[state=checked]:bg-accent data-[state=indeterminate]:border-accent data-[state=indeterminate]:bg-accent"
    >
      <RCheckbox.Indicator>
        <svg viewBox="0 0 12 12" className="size-3.5 fill-none stroke-accent-ink stroke-2" aria-hidden>
          <path d={checked === "indeterminate" ? "M2.5 6h7" : "m2 6.5 2.7 2.7L10 3.5"} />
        </svg>
      </RCheckbox.Indicator>
    </RCheckbox.Root>
  );
}

export function Switch({ checked, onChange, label }: { checked: boolean; onChange: (v: boolean) => void; label: string }) {
  return (
    <RSwitch.Root checked={checked} onCheckedChange={onChange} aria-label={label} className="h-6 w-11 shrink-0 rounded-full border border-muted bg-sunken p-0.5 data-[state=checked]:border-accent data-[state=checked]:bg-accent">
      <RSwitch.Thumb className="block size-4.5 rounded-full bg-muted transition-transform data-[state=checked]:translate-x-5 data-[state=checked]:bg-accent-ink" />
    </RSwitch.Root>
  );
}

export function Empty({ icon, title, children, action }: { icon: ReactNode; title: string; children?: ReactNode; action?: ReactNode }) {
  return (
    <Panel className="grid min-h-72 place-items-center p-10 text-center">
      <div>
        <div className="mx-auto mb-4 grid size-14 place-items-center rounded-2xl bg-accent-soft text-accent">{icon}</div>
        <h2 className="text-lg font-semibold">{title}</h2>
        {children && <p className="mx-auto mt-1 max-w-[52ch] text-muted">{children}</p>}
        {action && <div className="mt-5 flex justify-center gap-2">{action}</div>}
      </div>
    </Panel>
  );
}

export function Progress({ value }: { value: number | null }) {
  return (
    <div role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={value === null ? undefined : Math.round(value * 100)} className="h-2 overflow-hidden rounded-full bg-sunken">
      <div className={`h-full rounded-full bg-accent ${value === null ? "indeterminate w-2/5" : "transition-[width]"}`} style={value === null ? undefined : { width: `${value * 100}%` }} />
    </div>
  );
}

export function ScanProgress({ job }: { job: JobProgress }) {
  return (
    <Panel className="p-8" label="Scan progress">
      <div className="mb-4 flex items-center justify-between gap-4">
        <div>
          <h2 className="text-lg font-semibold">{job.phase}</h2>
          <p className="nums text-muted">
            {count(job.items)}
            {job.total ? ` of ${count(job.total)}` : ""} items, {bytes(job.bytes)}, {Math.floor(job.elapsedMs / 1000)} s
          </p>
        </div>
        <Button onClick={() => void api.cancel(job.jobId)}>Stop scan</Button>
      </div>
      <Progress value={job.total ? job.items / job.total : null} />
      <p className="mt-4 text-muted">Scanning only reads. Nothing is changed.</p>
    </Panel>
  );
}

/** Slim progress for a rescan, so the earlier result stays usable meanwhile. */
export function RescanProgress({ job }: { job: JobProgress }) {
  return (
    <Panel className="mb-5 px-5 py-4" label="Scan progress">
      <div className="mb-3 flex items-center justify-between gap-4">
        <p className="nums">
          <span className="font-semibold">{job.phase}</span> <span className="text-muted">{count(job.items)} items, {bytes(job.bytes)}. The last result stays here until this one is ready.</span>
        </p>
        <Button onClick={() => void api.cancel(job.jobId)}>Stop scan</Button>
      </div>
      <Progress value={job.total ? job.items / job.total : null} />
    </Panel>
  );
}

export function Notice({ tone = "warn", children, onClose }: { tone?: "good" | "warn" | "danger"; children: ReactNode; onClose?: () => void }) {
  return (
    <div role={tone === "good" ? "status" : "alert"} className={`mb-5 flex items-start justify-between gap-4 rounded-xl px-4 py-3 ${{ good: "bg-accent-soft text-accent", warn: "bg-warn-soft text-warn", danger: "bg-danger-soft text-danger" }[tone]}`}>
      <div>{children}</div>
      {onClose && (
        <button type="button" aria-label="Dismiss" onClick={onClose}>
          <X size={18} />
        </button>
      )}
    </div>
  );
}

export function Modal({ title, description, children, footer, onClose, wide }: { title: string; description: string; children?: ReactNode; footer?: ReactNode; onClose?: () => void; wide?: boolean }) {
  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose?.()}>
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 bg-black/45" />
        <Dialog.Content className={`fixed top-1/2 left-1/2 flex max-h-[85vh] w-[calc(100vw-48px)] -translate-x-1/2 -translate-y-1/2 flex-col rounded-2xl border border-line bg-surface shadow-2xl ${wide ? "max-w-2xl" : "max-w-lg"}`}>
          <div className="p-6 pb-4">
            <Dialog.Title className="text-xl font-semibold">{title}</Dialog.Title>
            <Dialog.Description className="mt-1 text-muted">{description}</Dialog.Description>
          </div>
          {children && <div className="min-h-0 overflow-y-auto px-6 pb-2">{children}</div>}
          {footer && <div className="flex justify-end gap-2 p-6 pt-4">{footer}</div>}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
