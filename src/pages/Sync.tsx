import { useState } from "react";
import { Link } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw, RotateCcw, X } from "lucide-react";
import { can, get, post, type Job, type Session, type SyncSummary } from "../api";
import { Badge, Button, Card, Empty, ErrorBox, Notice, PageHeader, Select, Spinner, errText, useToast, when } from "../ui";

type Hist = { kind: string; label: string; target_id: string; outcome: string; message: string; at: string };
const tone = (s: string) => ({ failed: "red", running: "blue", queued: "amber", done: "green", ok: "green", error: "red" })[s] as "red" | "blue" | "amber" | "green" | undefined;

export default function SyncPage({ session }: { session: Session }) {
  const qc = useQueryClient();
  const toast = useToast();
  const [status, setStatus] = useState("open");
  const q = useQuery({ queryKey: ["sync", status], queryFn: () => get<{ summary: SyncSummary; jobs: Job[]; history: Hist[] }>(`/api/sync?status=${status}`), refetchInterval: 10_000 });
  const manage = can(session, "sync.manage");
  const act = async (path: string, msg: string) => {
    try {
      await post(path);
      toast(msg);
      qc.invalidateQueries({ queryKey: ["sync"] });
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  if (q.isLoading) return <Spinner />;
  if (q.error) return <ErrorBox error={q.error} retry={q.refetch} />;
  const { summary: s, jobs, history } = q.data!;
  return (
    <div className="mx-auto max-w-6xl">
      <PageHeader
        title="Synchronization"
        subtitle="Everything waiting to go to Google Drive and the website sheet. Work is saved here first and retried until it succeeds."
        actions={
          manage && (
            <>
              <Button onClick={() => act("/api/sync/run", "Sync started")}>
                <RefreshCw className="size-4" /> Sync now
              </Button>
              {s.failed > 0 && (
                <Button onClick={() => act("/api/sync/retry-all", "Retrying failed items")}>
                  <RotateCcw className="size-4" /> Retry all failed
                </Button>
              )}
              <Button variant="ghost" onClick={() => confirm("Rewrite every listed vehicle in the sheet? Use this after changing the sheet by hand.") && act("/api/sync/resync-all", "Every listed vehicle queued")}>
                Resync everything
              </Button>
            </>
          )
        }
      />
      {s.online === false && <div className="mb-3"><Notice tone="warn">No internet connection. Changes are kept and sent when the connection returns.</Notice></div>}
      <div className="mb-4 grid grid-cols-2 gap-3 md:grid-cols-5">
        {[["Waiting", s.queued], ["Running", s.running], ["Failed", s.failed], ["Photos uploading", s.photos_pending], ["Done today", s.done_today]].map(([l, n]) => (
          <div key={l} className="rounded-xl border border-border bg-panel p-3">
            <div className="text-[13px] text-text-2">{l}</div>
            <div className={`tabular text-[22px] font-semibold ${l === "Failed" && Number(n) > 0 ? "text-danger" : ""}`}>{n}</div>
          </div>
        ))}
      </div>
      <Card title="Jobs" actions={<Select label="Show" value={status} onChange={setStatus} options={[["open", "Waiting and failed"], ["failed", "Failed"], ["done", "Done"], ["cancelled", "Cancelled"], ["all", "All"]]} />}>
        {jobs.length === 0 ? (
          <Empty title="Nothing waiting">Last success: {when(s.last_success)}</Empty>
        ) : (
          <div className="overflow-auto">
            <table className="data">
              <thead>
                <tr><th>What</th><th>For</th><th>Status</th><th className="text-right">Tries</th><th>Next try</th><th>Problem</th><th /></tr>
              </thead>
              <tbody>
                {jobs.map((j) => (
                  <tr key={j.id}>
                    <td>{j.label}</td>
                    <td>{j.target ?? "—"}</td>
                    <td><Badge tone={tone(j.status)}>{j.status}</Badge></td>
                    <td className="tabular text-right">{j.attempts}</td>
                    <td>{j.status === "queued" ? when(j.next_attempt_at) : "—"}</td>
                    <td className="max-w-80 text-[13px] text-danger">{j.last_error}</td>
                    <td className="whitespace-nowrap">
                      {manage && (j.status === "failed" || j.status === "queued") && (
                        <>
                          <Button size="sm" variant="ghost" aria-label="Retry now" onClick={() => act(`/api/sync/${j.id}/retry`, "Retrying")}><RotateCcw className="size-4" /></Button>
                          <Button size="sm" variant="ghost" aria-label="Cancel" onClick={() => act(`/api/sync/${j.id}/cancel`, "Cancelled")}><X className="size-4" /></Button>
                        </>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
      <Card title="Recent results" className="mt-4">
        {history.length === 0 ? <p className="text-text-2">Nothing yet.</p> : (
          <ul className="flex flex-col gap-1.5 text-[13px]">
            {history.map((h, i) => (
              <li key={i} className="flex flex-wrap items-center gap-2">
                <Badge tone={tone(h.outcome) ?? "gray"}>{h.outcome}</Badge>
                <span>{h.label}</span>
                <span className="text-text-2">{h.message}</span>
                <span className="ml-auto text-text-3">{when(h.at)}</span>
              </li>
            ))}
          </ul>
        )}
      </Card>
      <p className="mt-3 text-[12px] text-text-3">A vehicle shows on the website only after the website reads the sheet again. <Link className="underline" to="/inventory?web_state=awaiting_refresh">See vehicles awaiting a website refresh</Link>.</p>
    </div>
  );
}
