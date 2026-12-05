// First run: create the administrator, then walk through dealership, phones and Google.
// Every step after the first can be skipped and finished later in Settings (which also has Website).

import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, post, setCsrf, type Session } from "../api";
import type { SetupStatus } from "../App";
import { Button, Card, ErrorBox, Notice, TextInput, cx } from "../ui";
import { DealershipSection, GoogleSection, NetworkSection } from "./Settings";

const STEPS = ["Administrator", "Dealership", "Phones & network", "Google", "Finish"];

export default function Setup({ status, session }: { status: SetupStatus; session: Session | null }) {
  const [step, setStep] = useState(session ? 1 : 0);
  const next = () => setStep((s) => Math.min(s + 1, STEPS.length - 1));
  return (
    <div className="min-h-full bg-bg p-3 sm:p-6">
      <div className="mx-auto max-w-4xl">
        <div className="mb-4 flex flex-wrap items-center gap-3">
          <div className="shrink-0 rounded-lg bg-white px-2.5 py-1.5">
            <img src="/brand/surratt-logo-horizontal.jpg" alt="Surratt Auto Center" className="h-8" />
          </div>
          <div>
            <h1 className="text-xl font-semibold">Set up the Surratt Auto Inventory Manager</h1>
            <p className="text-text-2">Version {status.version}</p>
          </div>
        </div>
        <ol className="mb-4 flex flex-wrap gap-1" aria-label="Steps">
          {STEPS.map((s, i) => (
            <li key={s}>
              <button
                disabled={!session || i === 0}
                onClick={() => setStep(i)}
                aria-current={i === step ? "step" : undefined}
                className={cx("rounded-full px-3 py-1 text-[13px]", i === step ? "bg-accent text-accent-fg" : i < step ? "bg-success-soft text-success" : "bg-hover text-text-2")}
              >
                {i + 1}. {s}
              </button>
            </li>
          ))}
        </ol>
        {step === 0 && <AdminStep local={status.local} onDone={next} />}
        {step === 1 && (
          <Card title="Dealership details" actions={<Button variant="ghost" onClick={next}>Skip</Button>}>
            <p className="mb-3 text-text-2">Used on Buyer's Guides and exports.</p>
            <DealershipSection onSaved={next} />
          </Card>
        )}
        {step === 2 && (
          <Card title="Phones and other computers" actions={<Button onClick={next}>Next</Button>}>
            <NetworkSection />
          </Card>
        )}
        {step === 3 && (
          <Card title="Google Drive and the website sheet" actions={<Button onClick={next}>Next</Button>}>
            <p className="mb-3 text-text-2">Photos and documents go to Google Drive; the website reads its inventory from a Google Sheet. Sign in once and the app makes its Drive folder and the website sheet by itself. You can also do this later in Settings → Google.</p>
            <GoogleSection />
          </Card>
        )}
        {step === 4 && <Finish />}
      </div>
    </div>
  );
}

function AdminStep({ local, onDone }: { local: boolean; onDone: () => void }) {
  const qc = useQueryClient();
  const [f, setF] = useState({ display_name: "", username: "", password: "", confirm: "" });
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<unknown>(null);
  if (!local)
    return (
      <Card title="Not set up yet">
        <Notice tone="warn">The first administrator must be created on the dealership computer itself. Open the Inventory Manager there.</Notice>
      </Card>
    );
  const go = async (e: React.FormEvent) => {
    e.preventDefault();
    if (f.password !== f.confirm) return setErr(new Error("The two passwords don't match."));
    setBusy(true);
    setErr(null);
    try {
      const s = await api<Session>("/api/setup/admin", { body: { username: f.username, display_name: f.display_name, password: f.password, role: "admin" } });
      setCsrf(s.csrf);
      qc.setQueryData(["session"], s);
      qc.setQueryData(["setup"], (x: object) => ({ ...x, needs_admin: false }));
      onDone();
    } catch (x) {
      setErr(x);
    } finally {
      setBusy(false);
    }
  };
  const set = (k: keyof typeof f) => (v: string) => setF({ ...f, [k]: v });
  return (
    <Card title="Create the administrator account">
      <form onSubmit={go} className="flex max-w-sm flex-col gap-3">
        <TextInput label="Your name" value={f.display_name} onChange={set("display_name")} required />
        <TextInput label="Username" value={f.username} onChange={(v) => set("username")(v.toLowerCase())} autoCapitalize="none" autoComplete="username" required />
        <TextInput label="Password" type="password" value={f.password} onChange={set("password")} autoComplete="new-password" hint="At least 10 characters." required />
        <TextInput label="Password again" type="password" value={f.confirm} onChange={set("confirm")} autoComplete="new-password" required />
        <ErrorBox error={err} />
        <Button type="submit" variant="primary" busy={busy}>Create and continue</Button>
      </form>
    </Card>
  );
}

function Finish() {
  const qc = useQueryClient();
  const [err, setErr] = useState<unknown>(null);
  const done = async () => {
    try {
      await post("/api/setup/complete");
      await qc.invalidateQueries();
      location.href = "/";
    } catch (e) {
      setErr(e);
    }
  };
  return (
    <Card title="All set">
      <ul className="mb-4 ml-5 list-disc space-y-1 text-text-2">
        <li>Add employees in Settings → Users.</li>
        <li>Bring in current inventory with Inventory → Import: a spreadsheet (a download of the current website sheet works), a folder or zip with photos, or a web page.</li>
        <li>When the inventory sheet looks right, point the website's collection at it (docs/BOLT_ON.md).</li>
        <li>Backups run automatically; you can also make one in Backups.</li>
        <li>Reinstalled the app, or moving from another computer? Restore your inventory in Backups: the data from before a reinstall is listed there as "before-reinstall".</li>
      </ul>
      <ErrorBox error={err} />
      <Button variant="primary" onClick={done}>Start using the app</Button>
    </Card>
  );
}
