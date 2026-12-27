import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { AlertTriangle, Camera, FileWarning, Plus, RefreshCw } from "lucide-react";
import { can, get, type AuditEntry, type Session, type SyncSummary } from "../api";
import { Badge, Button, Card, ErrorBox, PageHeader, Spinner, money, when } from "../ui";

type Dash = {
  on_lot: number;
  available: number;
  draft: number;
  reserved: number;
  live: number;
  listed: number;
  sold_30: number;
  no_photos: number;
  no_guide: number;
  no_price: number;
  avg_days: number;
  aging_60: number;
  inventory_value: number;
  invested?: number;
  gross_30?: number;
  sync: SyncSummary;
  recent: Pick<AuditEntry, "id" | "at" | "username" | "vehicle_id" | "summary">[];
};

function Stat({ label, value, to, tone }: { label: string; value: React.ReactNode; to?: string; tone?: "warn" | "danger" }) {
  const body = (
    <div className="rounded-xl border border-border bg-panel p-4 transition hover:border-border-strong">
      <div className="text-[13px] text-text-2">{label}</div>
      <div className={`tabular mt-1 text-[26px] font-semibold ${tone === "danger" ? "text-danger" : tone === "warn" ? "text-warn" : ""}`}>{value}</div>
    </div>
  );
  return to ? <Link to={to}>{body}</Link> : body;
}

export default function Dashboard({ session }: { session: Session }) {
  const q = useQuery({ queryKey: ["dashboard"], queryFn: () => get<Dash>("/api/dashboard"), refetchInterval: 60_000 });
  if (q.isLoading) return <Spinner />;
  if (q.error) return <ErrorBox error={q.error} retry={q.refetch} />;
  const d = q.data!;
  const s = d.sync;
  return (
    <div className="mx-auto max-w-6xl">
      <PageHeader
        title="Dashboard"
        subtitle={`Welcome, ${session.user.display_name}.`}
        actions={
          can(session, "vehicles.edit") && (
            <Link to="/vehicles/new">
              <Button variant="primary">
                <Plus className="size-4" /> Add vehicle
              </Button>
            </Link>
          )
        }
      />
      {s.failed > 0 && (
        <Link to="/sync" className="mb-4 flex items-center gap-2 rounded-lg border border-danger/30 bg-danger-soft px-3 py-2 text-danger">
          <AlertTriangle className="size-4" /> {s.failed} website update{s.failed === 1 ? "" : "s"} failed. Open Synchronization to see why and retry.
        </Link>
      )}
      <div className="grid grid-cols-2 gap-3 md:grid-cols-4">
        <Stat label="On the lot" value={d.on_lot} to="/inventory" />
        <Stat label="Listed on the website" value={d.listed} to="/inventory?status=available" />
        <Stat label="Drafts" value={d.draft} to="/inventory?status=draft" />
        <Stat label="Sold (30 days)" value={d.sold_30} to="/sold" />
        <Stat label="Average days in stock" value={d.avg_days} />
        <Stat label="Over 60 days" value={d.aging_60} tone={d.aging_60 ? "warn" : undefined} />
        <Stat label="Asking-price total" value={money(d.inventory_value)} />
        {d.invested !== undefined ? <Stat label="Invested (on lot)" value={money(d.invested)} /> : <Stat label="Reserved" value={d.reserved} />}
      </div>
      <div className="mt-4 grid gap-4 lg:grid-cols-3">
        <Card title="Needs attention" className="lg:col-span-1">
          <ul className="flex flex-col gap-2">
            <li>
              <Link className="flex items-center justify-between hover:underline" to="/inventory?missing_photos=1">
                <span className="flex items-center gap-2">
                  <Camera className="size-4 text-text-3" /> Without photos
                </span>
                <Badge tone={d.no_photos ? "amber" : "green"}>{d.no_photos}</Badge>
              </Link>
            </li>
            <li>
              <Link className="flex items-center justify-between hover:underline" to="/inventory?missing_documents=1">
                <span className="flex items-center gap-2">
                  <FileWarning className="size-4 text-text-3" /> Without a Buyer's Guide
                </span>
                <Badge tone={d.no_guide ? "amber" : "green"}>{d.no_guide}</Badge>
              </Link>
            </li>
            <li className="flex items-center justify-between">
              <span>Without a price</span>
              <Badge tone={d.no_price ? "amber" : "green"}>{d.no_price}</Badge>
            </li>
            {d.gross_30 !== undefined && (
              <li className="flex items-center justify-between">
                <span>Gross profit (sold, 30 days)</span>
                <span className="tabular font-semibold">{money(d.gross_30)}</span>
              </li>
            )}
          </ul>
        </Card>
        <Card
          title="Website sync"
          className="lg:col-span-1"
          actions={
            <Link to="/sync">
              <Button size="sm">
                <RefreshCw className="size-3.5" /> Open
              </Button>
            </Link>
          }
        >
          <dl className="grid grid-cols-2 gap-y-2">
            <dt className="text-text-2">Waiting</dt>
            <dd className="tabular text-right">{s.queued + s.running}</dd>
            <dt className="text-text-2">Photos uploading</dt>
            <dd className="tabular text-right">{s.photos_pending}</dd>
            <dt className="text-text-2">Failed</dt>
            <dd className={`tabular text-right ${s.failed ? "font-semibold text-danger" : ""}`}>{s.failed}</dd>
            <dt className="text-text-2">Done today</dt>
            <dd className="tabular text-right">{s.done_today}</dd>
            <dt className="text-text-2">Last success</dt>
            <dd className="text-right">{when(s.last_success)}</dd>
            <dt className="text-text-2">Internet</dt>
            <dd className="text-right">{s.online === false ? <Badge tone="red">Offline</Badge> : s.online ? <Badge tone="green">Online</Badge> : "—"}</dd>
          </dl>
        </Card>
        <Card title="Recent activity" className="lg:col-span-1">
          {d.recent.length === 0 ? (
            <p className="text-text-2">Nothing yet.</p>
          ) : (
            <ul className="flex flex-col gap-2 text-[13px]">
              {d.recent.map((e) => (
                <li key={e.id}>
                  <div className="truncate">{e.vehicle_id ? <Link className="hover:underline" to={`/vehicles/${e.vehicle_id}`}>{e.summary}</Link> : e.summary}</div>
                  <div className="text-text-3">
                    {e.username} · {when(e.at)}
                  </div>
                </li>
              ))}
            </ul>
          )}
        </Card>
      </div>
    </div>
  );
}
