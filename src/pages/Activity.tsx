import { useState } from "react";
import { Link } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { Download } from "lucide-react";
import { apiBlob, get, qs, saveBlob, type AuditEntry } from "../api";
import { Button, Empty, ErrorBox, PageHeader, Spinner, errText, useToast, when } from "../ui";

export default function ActivityPage() {
  const toast = useToast();
  const [f, setF] = useState({ q: "", user: "", from: "", to: "" });
  const [open, setOpen] = useState<string | null>(null);
  const query = { q: f.q || undefined, user: f.user || undefined, from: f.from || undefined, to: f.to ? `${f.to}T23:59:59` : undefined, limit: 500 };
  const r = useQuery({ queryKey: ["audit", query], queryFn: () => get<AuditEntry[]>(`/api/audit${qs(query)}`) });
  const csv = async () => {
    try {
      saveBlob(await apiBlob(`/api/audit.csv${qs({ ...query, limit: undefined })}`), "activity-log.csv");
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  const set = (k: keyof typeof f) => (e: React.ChangeEvent<HTMLInputElement>) => setF({ ...f, [k]: e.target.value });
  return (
    <div className="mx-auto max-w-6xl">
      <PageHeader title="Activity log" subtitle="Who changed what, and when. Kept permanently." actions={<Button onClick={csv}><Download className="size-4" /> CSV</Button>} />
      <div className="mb-3 grid grid-cols-2 gap-2 md:grid-cols-4">
        <input className="field" placeholder="Search" aria-label="Search" value={f.q} onChange={set("q")} />
        <input className="field" placeholder="User" aria-label="User" value={f.user} onChange={set("user")} />
        <input className="field" type="date" aria-label="From" value={f.from} onChange={set("from")} />
        <input className="field" type="date" aria-label="To" value={f.to} onChange={set("to")} />
      </div>
      <ErrorBox error={r.error} retry={r.refetch} />
      {r.isLoading ? <Spinner /> : !r.data?.length ? <Empty title="No matching activity" /> : (
        <div className="overflow-auto rounded-xl border border-border bg-panel">
          <table className="data">
            <thead><tr><th>When</th><th>Who</th><th>What</th><th>Vehicle</th><th>From</th></tr></thead>
            <tbody>
              {r.data.map((e) => (
                <tr key={e.id} className="cursor-pointer align-top" onClick={() => setOpen(open === e.id ? null : e.id)}>
                  <td className="whitespace-nowrap">{when(e.at)}</td>
                  <td>{e.username}</td>
                  <td>
                    {e.summary}
                    {open === e.id && (e.before != null || e.after != null) && (
                      <pre className="mt-2 max-w-xl overflow-auto rounded bg-panel-2 p-2 text-[12px]">{JSON.stringify({ before: e.before, after: e.after }, null, 2)}</pre>
                    )}
                  </td>
                  <td>{e.vehicle_id ? <Link className="hover:underline" to={`/vehicles/${e.vehicle_id}`} onClick={(x) => x.stopPropagation()}>{e.vehicle ?? "Open"}</Link> : "—"}</td>
                  <td className="text-text-3">{e.ip}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
