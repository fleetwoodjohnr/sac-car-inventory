import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { DatabaseBackup, Download, ExternalLink, RotateCcw, Upload } from "lucide-react";
import { api, can, isLocal, apiBlob, get, post, saveBlob, type Session } from "../api";
import { scheduleText, type Schedule } from "./Settings";
import { Badge, Button, Card, Empty, ErrorBox, Modal, Notice, PageHeader, Spinner, errText, useToast, when } from "../ui";

type Manifest = { app_version: string; schema_version: number; created_at: string; reason: string; files: unknown[] };
type BackupFile = { file_name: string; size: number; manifest: Manifest | null; error: string | null };
type Hist = { at: string; reason: string; file_name: string; size: number; destination: string; ok: boolean; error: string | null };

const mb = (n: number) => `${(n / 1048576).toFixed(1)} MB`;

export default function Backups({ session }: { session: Session }) {
  const toast = useToast();
  const q = useQuery({ queryKey: ["backups"], queryFn: () => get<{ files: BackupFile[]; history: Hist[]; dir: string; schedule: Schedule }>("/api/backups") });
  const [busy, setBusy] = useState(false);
  const [restore, setRestore] = useState<{ name?: string; file?: File } | null>(null);
  const now = async () => {
    setBusy(true);
    try {
      const r = await post<{ file: string }>("/api/backups");
      toast(`Backup ${r.file} made`);
      void q.refetch();
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy(false);
    }
  };
  const download = async (name: string) => {
    try {
      saveBlob(await apiBlob(`/api/backups/${encodeURIComponent(name)}`), name);
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  if (q.isLoading) return <Spinner />;
  if (q.error) return <ErrorBox error={q.error} retry={q.refetch} />;
  const d = q.data!;
  return (
    <div className="mx-auto max-w-5xl">
      <PageHeader
        title="Backups"
        subtitle={
          <>
            Each backup holds the database, photos and documents. Stored in <code className="text-[12px]">{d.dir}</code>. Automatic backups: <strong>{scheduleText(d.schedule)}</strong>
            {can(session, "settings.manage") && <> (<Link className="text-accent-ink underline" to="/settings/app">change</Link>)</>}.
          </>
        }
        actions={<Button variant="primary" busy={busy} onClick={now}><DatabaseBackup className="size-4" /> Back up now</Button>}
      />
      {!isLocal() && <div className="mb-3"><Notice tone="info">Restoring is only possible on the dealership computer itself.</Notice></div>}
      <Card title="Backup files" actions={isLocal() && (
        <label className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-lg border border-border-strong px-2.5 text-[13px] font-medium hover:bg-hover">
          <Upload className="size-4" /> Restore from a file…
          <input type="file" accept=".zip" className="sr-only" onChange={(e) => (e.target.files?.[0] && setRestore({ file: e.target.files[0] }), (e.target.value = ""))} />
        </label>
      )}>
        {d.files.length === 0 ? <Empty title="No backups yet" /> : (
          <ul className="flex flex-col gap-1.5">
            {d.files.map((f) => (
              <li key={f.file_name} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border px-3 py-2">
                <span>
                  <span className="font-medium">{f.file_name}</span>
                  <span className="block text-[12px] text-text-3">
                    {mb(f.size)} {f.manifest ? `· ${when(f.manifest.created_at)} · ${f.manifest.reason} · app ${f.manifest.app_version}` : ""}
                  </span>
                  {f.error && <Badge tone="red">{f.error}</Badge>}
                </span>
                <span className="flex gap-1">
                  <Button size="sm" onClick={() => download(f.file_name)}><Download className="size-3.5" /> Download</Button>
                  {isLocal() && !f.error && <Button size="sm" onClick={() => setRestore({ name: f.file_name })}><RotateCcw className="size-3.5" /> Restore</Button>}
                </span>
              </li>
            ))}
          </ul>
        )}
      </Card>
      <Card title="History" className="mt-4">
        {d.history.length === 0 ? <p className="text-text-2">Nothing yet.</p> : (
          <table className="data">
            <thead><tr><th>When</th><th>Why</th><th>Where</th><th>Size</th><th>Result</th></tr></thead>
            <tbody>
              {d.history.map((h, i) => (
                <tr key={i}>
                  <td>{when(h.at)}</td><td>{h.reason}</td><td>{h.destination === "drive" ? "Google Drive" : "This computer"}</td><td>{mb(h.size)}</td>
                  <td>{h.ok ? <Badge tone="green">OK</Badge> : <Badge tone="red">{h.error ?? "Failed"}</Badge>}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Card>
      {restore && <RestoreDialog target={restore} onClose={() => setRestore(null)} />}
    </div>
  );
}

type Restored = {
  manifest: Manifest;
  connected: boolean;
  google: { root_folder_id: string; root_folder_name: string; spreadsheet_id: string; spreadsheet_name: string; notice: string } | null;
};

function RestoreDialog({ target, onClose }: { target: { name?: string; file?: File }; onClose: () => void }) {
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<unknown>(null);
  const [done, setDone] = useState<Restored | null>(null);
  const go = async () => {
    setBusy(true);
    setErr(null);
    try {
      if (target.file) {
        const fd = new FormData();
        fd.append("file", target.file, target.file.name);
        setDone(await api<Restored>("/api/backups/upload-restore", { form: fd }));
      } else setDone(await post<Restored>(`/api/backups/${encodeURIComponent(target.name!)}/restore`));
    } catch (e) {
      setErr(e);
      setBusy(false);
    }
  };
  // Users and sign-ins come from the backup too, so start again from the top.
  const leave = () => (location.href = "/");
  if (done) {
    const g = done.google;
    return (
      <Modal open title="Backup restored" onClose={leave} footer={<Button variant="primary" onClick={leave}>Continue</Button>}>
        <div className="flex flex-col gap-3">
          <p>Restored the backup from {when(done.manifest.created_at)}.</p>
          {g?.spreadsheet_id ? (
            <p>
              Sending everything to Google now: the sheet{" "}
              <a className="text-accent-ink underline" target="_blank" rel="noreferrer" href={`https://docs.google.com/spreadsheets/d/${g.spreadsheet_id}/edit`}>“{g.spreadsheet_name}” <ExternalLink className="inline size-3" /></a>{" "}
              in the folder{" "}
              <a className="text-accent-ink underline" target="_blank" rel="noreferrer" href={`https://drive.google.com/drive/folders/${g.root_folder_id}`}>“{g.root_folder_name}” <ExternalLink className="inline size-3" /></a>. Watch it finish in Synchronization.
            </p>
          ) : done.connected ? (
            <Notice tone="warn">Google couldn't be checked just now (offline?). The app sends everything once it can; see Settings → Google and Synchronization.</Notice>
          ) : (
            <Notice tone="warn">Google isn't signed in on this computer. Sign in in Settings → Google to send the restored inventory to Drive and the website sheet.</Notice>
          )}
          {g?.notice && <Notice tone="warn">{g.notice}</Notice>}
        </div>
      </Modal>
    );
  }
  return (
    <Modal open title="Restore a backup" onClose={onClose} footer={<><Button onClick={onClose}>Cancel</Button><Button variant="danger" busy={busy} disabled={typed !== "RESTORE"} onClick={go}>Restore</Button></>}>
      <div className="flex flex-col gap-3">
        <p>This replaces all inventory, photos, documents, users and settings on this computer with the copy in <strong>{target.name ?? target.file?.name}</strong>.</p>
        <p className="text-text-2">A copy of the current data is kept first, so you can go back. Afterwards the website sheet is rewritten to match.</p>
        <label className="flex flex-col gap-1">
          <span className="text-[13px] font-medium text-text-2">Type RESTORE to confirm</span>
          <input className="field" value={typed} onChange={(e) => setTyped(e.target.value)} />
        </label>
        <ErrorBox error={err} />
      </div>
    </Modal>
  );
}
