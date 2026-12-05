// Small, accessible building blocks shared by every page.

import { createContext, useCallback, useContext, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { Eye, EyeOff, Loader2, X } from "lucide-react";
import { ApiError } from "./api";

export function cx(...c: (string | false | null | undefined)[]) {
  return c.filter(Boolean).join(" ");
}

type BtnProps = React.ButtonHTMLAttributes<HTMLButtonElement> & { variant?: "primary" | "secondary" | "ghost" | "danger"; busy?: boolean; size?: "sm" | "md" };
export function Button({ variant = "secondary", busy, size = "md", className, children, disabled, ...rest }: BtnProps) {
  const v = {
    primary: "bg-accent text-accent-fg hover:brightness-110 border-transparent",
    secondary: "bg-panel border-border-strong hover:bg-hover",
    ghost: "border-transparent hover:bg-hover",
    danger: "bg-danger text-white border-transparent hover:brightness-110",
  }[variant];
  return (
    <button
      type="button"
      {...rest}
      disabled={disabled || busy}
      className={cx(
        "inline-flex items-center justify-center gap-1.5 rounded-lg border font-medium whitespace-nowrap transition disabled:opacity-50 disabled:cursor-not-allowed",
        size === "sm" ? "h-8 px-2.5 text-[13px]" : "h-10 px-3.5",
        v,
        className,
      )}
    >
      {busy && <Loader2 className="size-4 animate-spin" aria-hidden />}
      {children}
    </button>
  );
}

export function Field({ label, hint, error, children, className }: { label: string; hint?: ReactNode; error?: string | null; children: (id: string) => ReactNode; className?: string }) {
  const id = useId();
  return (
    <div className={cx("flex flex-col gap-1", className)}>
      <label htmlFor={id} className="text-[13px] font-medium text-text-2">
        {label}
      </label>
      {children(id)}
      {error ? (
        <p className="text-[12px] text-danger" role="alert">
          {error}
        </p>
      ) : hint ? (
        <p className="text-[12px] text-text-3">{hint}</p>
      ) : null}
    </div>
  );
}

export function TextInput({ label, value, onChange, hint, error, className, ...rest }: { label: string; value: string; onChange: (v: string) => void; hint?: ReactNode; error?: string | null } & Omit<React.InputHTMLAttributes<HTMLInputElement>, "value" | "onChange">) {
  const [shown, setShown] = useState(false);
  const password = rest.type === "password";
  return (
    <Field label={label} hint={hint} error={error} className={className}>
      {(id) => {
        const input = <input id={id} className={cx("field", password && "pr-10")} value={value} onChange={(e) => onChange(e.target.value)} aria-invalid={!!error} {...rest} type={password && shown ? "text" : rest.type} />;
        if (!password) return input;
        const Icon = shown ? EyeOff : Eye;
        return (
          <div className="relative">
            {input}
            <button type="button" className="absolute inset-y-0 right-0 flex w-10 items-center justify-center rounded-r-lg text-text-2 hover:text-text" aria-label={shown ? "Hide password" : "Show password"} aria-pressed={shown} onClick={() => setShown(!shown)}>
              <Icon className="size-4" aria-hidden />
            </button>
          </div>
        );
      }}
    </Field>
  );
}

export function TextArea({ label, value, onChange, hint, rows = 4, className }: { label: string; value: string; onChange: (v: string) => void; hint?: ReactNode; rows?: number; className?: string }) {
  return (
    <Field label={label} hint={hint} className={className}>
      {(id) => <textarea id={id} rows={rows} className="field" value={value} onChange={(e) => onChange(e.target.value)} />}
    </Field>
  );
}

export function Select({ label, value, onChange, options, hint, className }: { label: string; value: string; onChange: (v: string) => void; options: (string | [string, string])[]; hint?: ReactNode; className?: string }) {
  return (
    <Field label={label} hint={hint} className={className}>
      {(id) => (
        <select id={id} className="field" value={value} onChange={(e) => onChange(e.target.value)}>
          {options.map((o) => {
            const [v, l] = Array.isArray(o) ? o : [o, o];
            return (
              <option key={v} value={v}>
                {l}
              </option>
            );
          })}
        </select>
      )}
    </Field>
  );
}

export function Check({ label, checked, onChange, hint, disabled }: { label: ReactNode; checked: boolean; onChange: (v: boolean) => void; hint?: ReactNode; disabled?: boolean }) {
  return (
    <label className={cx("flex items-start gap-2.5 py-1", disabled ? "opacity-60" : "cursor-pointer")}>
      <input type="checkbox" className="mt-0.5 size-4 accent-[var(--accent)]" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      <span>
        <span className="font-medium">{label}</span>
        {hint && <span className="block text-[12px] text-text-3">{hint}</span>}
      </span>
    </label>
  );
}

export function Card({ title, actions, children, className }: { title?: ReactNode; actions?: ReactNode; children: ReactNode; className?: string }) {
  return (
    <section className={cx("rounded-xl border border-border bg-panel", className)}>
      {(title || actions) && (
        <header className="flex flex-wrap items-center justify-between gap-2 border-b border-border px-4 py-3">
          <h2 className="text-[15px] font-semibold">{title}</h2>
          <div className="flex flex-wrap gap-2">{actions}</div>
        </header>
      )}
      <div className="p-4">{children}</div>
    </section>
  );
}

export function PageHeader({ title, subtitle, actions }: { title: ReactNode; subtitle?: ReactNode; actions?: ReactNode }) {
  return (
    <div className="mb-4 flex flex-wrap items-end justify-between gap-3">
      <div>
        <h1 className="text-[22px] font-semibold tracking-tight">{title}</h1>
        {subtitle && <p className="text-text-2">{subtitle}</p>}
      </div>
      {actions && <div className="flex flex-wrap gap-2">{actions}</div>}
    </div>
  );
}

const tones = {
  gray: "bg-hover text-text-2",
  red: "bg-danger-soft text-danger",
  green: "bg-success-soft text-success",
  amber: "bg-warn-soft text-warn",
  blue: "bg-info-soft text-info",
  accent: "bg-accent-soft text-accent-ink",
};
export function Badge({ tone = "gray", children }: { tone?: keyof typeof tones; children: ReactNode }) {
  return <span className={cx("inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[12px] font-medium whitespace-nowrap", tones[tone])}>{children}</span>;
}

export const STATUS: Record<string, [string, keyof typeof tones]> = {
  draft: ["Draft", "gray"],
  available: ["Available", "green"],
  reserved: ["Reserved", "amber"],
  sold: ["Sold", "blue"],
};
export function StatusBadge({ status }: { status: string }) {
  const [l, t] = STATUS[status] ?? [status, "gray"];
  return <Badge tone={t}>{l}</Badge>;
}

export const WEB: Record<string, [string, keyof typeof tones, string]> = {
  saved_locally: ["Saved locally", "gray", "Not on the website. Saved on the dealership computer."],
  pending_sync: ["Pending sync", "amber", "Waiting to be sent to Google."],
  uploading_photos: ["Uploading photos", "amber", "Photos are being put online first."],
  synced: ["Synced to sheet", "blue", "Written to the website's Google Sheet."],
  awaiting_refresh: ["Awaiting website refresh", "blue", "In the sheet. The website shows it after its next refresh."],
  live: ["Verified live", "green", "Seen on the website."],
  failed: ["Sync failed", "red", "Couldn't update the website. See Synchronization."],
  unpublished: ["Unpublished", "gray", "Removed from the website."],
};
export function WebBadge({ state }: { state: string }) {
  const [l, t, d] = WEB[state] ?? [state, "gray", ""];
  return (
    <span title={d}>
      <Badge tone={t}>{l}</Badge>
    </span>
  );
}

export function Spinner({ label = "Loading…" }: { label?: string }) {
  return (
    <div className="flex items-center gap-2 p-6 text-text-2" role="status">
      <Loader2 className="size-5 animate-spin" aria-hidden /> {label}
    </div>
  );
}

export function ErrorBox({ error, retry }: { error: unknown; retry?: () => void }) {
  if (!error) return null;
  const msg = error instanceof Error ? error.message : String(error);
  return (
    <div role="alert" className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-danger/30 bg-danger-soft px-3 py-2 text-danger">
      <span>{msg}</span>
      {retry && (
        <Button size="sm" onClick={retry}>
          Try again
        </Button>
      )}
    </div>
  );
}

export function Notice({ tone = "info", children }: { tone?: "info" | "warn" | "success" | "danger"; children: ReactNode }) {
  const c = { info: "bg-info-soft border-info/25", warn: "bg-warn-soft border-warn/30", success: "bg-success-soft border-success/25", danger: "bg-danger-soft border-danger/30" }[tone];
  return <div className={cx("rounded-lg border px-3 py-2 text-[13px]", c)}>{children}</div>;
}

export function Empty({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="rounded-xl border border-dashed border-border-strong p-8 text-center">
      <p className="font-semibold">{title}</p>
      {children && <div className="mt-1 text-text-2">{children}</div>}
    </div>
  );
}

export function Modal({ title, open, onClose, children, footer, wide }: { title: string; open: boolean; onClose: () => void; children: ReactNode; footer?: ReactNode; wide?: boolean }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current;
    if (!d) return;
    if (open && !d.open) d.showModal();
    if (!open && d.open) d.close();
  }, [open]);
  return (
    <dialog
      ref={ref}
      onClose={onClose}
      onCancel={onClose}
      className={cx("m-auto w-[calc(100%-24px)] rounded-xl border border-border bg-panel p-0 text-text shadow-2xl backdrop:bg-black/40", wide ? "max-w-4xl" : "max-w-lg")}
    >
      {open && (
        <div className="flex max-h-[88vh] flex-col">
          <header className="flex items-center justify-between border-b border-border px-4 py-3">
            <h2 className="text-[16px] font-semibold">{title}</h2>
            <Button variant="ghost" size="sm" aria-label="Close" onClick={onClose}>
              <X className="size-4" />
            </Button>
          </header>
          <div className="overflow-auto p-4">{children}</div>
          {footer && <footer className="flex flex-wrap justify-end gap-2 border-t border-border px-4 py-3">{footer}</footer>}
        </div>
      )}
    </dialog>
  );
}

// ---------------------------------------------------------------- toasts

type Toast = { id: number; text: string; tone: "success" | "danger" | "info" };
const ToastCtx = createContext<(text: string, tone?: Toast["tone"]) => void>(() => {});
export const useToast = () => useContext(ToastCtx);
export const errText = (e: unknown) => (e instanceof ApiError || e instanceof Error ? e.message : String(e));

export function ToastProvider({ children }: { children: ReactNode }) {
  const [items, setItems] = useState<Toast[]>([]);
  const push = useCallback((text: string, tone: Toast["tone"] = "success") => {
    const id = Date.now() + Math.random();
    setItems((x) => [...x, { id, text, tone }]);
    setTimeout(() => setItems((x) => x.filter((t) => t.id !== id)), tone === "danger" ? 9000 : 4000);
  }, []);
  return (
    <ToastCtx.Provider value={push}>
      {children}
      <div className="no-print pointer-events-none fixed inset-x-0 bottom-3 z-50 flex flex-col items-center gap-2 px-3" aria-live="polite">
        {items.map((t) => (
          <div
            key={t.id}
            role={t.tone === "danger" ? "alert" : "status"}
            className={cx("pointer-events-auto max-w-lg rounded-lg px-4 py-2.5 text-white shadow-lg", t.tone === "danger" ? "bg-danger" : t.tone === "info" ? "bg-side" : "bg-success")}
          >
            {t.text}
          </div>
        ))}
      </div>
    </ToastCtx.Provider>
  );
}

// ---------------------------------------------------------------- formatting

export const money = (v: string | number | null | undefined) => {
  if (v === null || v === undefined || v === "") return "—";
  const n = typeof v === "number" ? v : Number(v);
  return Number.isFinite(n) ? n.toLocaleString("en-US", { style: "currency", currency: "USD", maximumFractionDigits: n % 1 ? 2 : 0 }) : String(v);
};
export const miles = (v: number | null | undefined) => (v === null || v === undefined ? "—" : `${v.toLocaleString("en-US")} mi`);
export const when = (iso: string | null | undefined) => (iso ? new Date(iso).toLocaleString() : "—");
export const day = (iso: string | null | undefined) => (iso ? new Date(iso).toLocaleDateString() : "—");
