import { useState } from "react";
import { Link } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { Download, FileJson, GitCompare, ScanLine, UploadCloud } from "lucide-react";
import { apiBlob, can, get, post, saveBlob, type Lookup, type Session, type VinHistoryItem } from "../api";
import { Badge, Button, Card, Empty, ErrorBox, Modal, PageHeader, Spinner, errText, useToast, when } from "../ui";
import { VinScanner } from "../VinScanner";
import { LookupSummary } from "./Vehicle";

const tone = (s: string) => (s === "ok" || s === "cached" ? "green" : s === "error" ? "red" : "amber") as "green" | "red" | "amber";

export default function VinPage({ session }: { session: Session }) {
  const toast = useToast();
  const [q, setQ] = useState("");
  const [vin, setVin] = useState("");
  const [scan, setScan] = useState(false);
  const [open, setOpen] = useState<string | null>(null);
  const [cmp, setCmp] = useState<string[]>([]);
  const [batch, setBatch] = useState(false);
  const hist = useQuery({ queryKey: ["vin-history", q], queryFn: () => get<VinHistoryItem[]>(`/api/vin-lookups?q=${encodeURIComponent(q)}`) });
  const lookup = async (v = vin) => {
    try {
      const l = await get<Lookup>(`/api/vin/${encodeURIComponent(v.trim().toUpperCase())}?refresh=true`);
      setOpen(l.id);
      setScan(false);
      void hist.refetch();
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  const pick = (id: string) => setCmp((c) => (c.includes(id) ? c.filter((x) => x !== id) : [...c, id].slice(-2)));
  return (
    <div className="mx-auto max-w-6xl">
      <PageHeader
        title="VIN lookups"
        subtitle="Every NHTSA lookup is kept with its raw answer."
        actions={
          <>
            <Button disabled={cmp.length !== 2} onClick={() => setOpen(`cmp:${cmp.join(",")}`)}>
              <GitCompare className="size-4" /> Compare 2
            </Button>
            <Button onClick={() => setBatch(true)}>Batch lookup</Button>
          </>
        }
      />
      <Card className="mb-4">
        {scan ? (
          <VinScanner onVin={(v) => void lookup(v)} onClose={() => setScan(false)} />
        ) : (
          <form className="flex flex-wrap items-end gap-2" onSubmit={(e) => (e.preventDefault(), void lookup())}>
            <label className="flex min-w-64 flex-1 flex-col gap-1">
              <span className="text-[13px] font-medium text-text-2">VIN</span>
              <input className="field font-mono" value={vin} onChange={(e) => setVin(e.target.value.toUpperCase().replace(/[^A-Z0-9]/g, "").slice(0, 17))} spellCheck={false} autoCapitalize="characters" />
            </label>
            <Button type="submit" variant="primary" disabled={vin.length < 11}>
              Look up
            </Button>
            <Button onClick={() => setScan(true)}>
              <ScanLine className="size-4" /> Scan
            </Button>
          </form>
        )}
      </Card>
      <input className="field mb-3 max-w-sm" placeholder="Filter by VIN or stock number" value={q} onChange={(e) => setQ(e.target.value)} aria-label="Filter lookups" />
      <ErrorBox error={hist.error} retry={hist.refetch} />
      {hist.isLoading ? (
        <Spinner />
      ) : !hist.data?.length ? (
        <Empty title="No lookups yet" />
      ) : (
        <div className="overflow-auto rounded-xl border border-border bg-panel">
          <table className="data">
            <thead>
              <tr>
                <th className="w-8" aria-label="Compare" />
                <th>When</th>
                <th>VIN</th>
                <th>Result</th>
                <th>Vehicle</th>
                <th>By</th>
              </tr>
            </thead>
            <tbody>
              {hist.data.map((h) => (
                <tr key={h.id} className="cursor-pointer" onClick={() => setOpen(h.id)}>
                  <td onClick={(e) => e.stopPropagation()}>
                    <input type="checkbox" aria-label="Pick for comparison" checked={cmp.includes(h.id)} onChange={() => pick(h.id)} />
                  </td>
                  <td>{when(h.requested_at)}</td>
                  <td className="font-mono text-[12px]">{h.vin}</td>
                  <td>
                    <Badge tone={tone(h.status)}>{h.status}</Badge> <span className="text-text-2">{h.summary || h.error_text}</span>
                  </td>
                  <td>{h.vehicle_id ? <Link className="hover:underline" to={`/vehicles/${h.vehicle_id}`} onClick={(e) => e.stopPropagation()}>#{h.vehicle}</Link> : "—"}</td>
                  <td>{h.username ?? "—"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {open && (open.startsWith("cmp:") ? <Compare ids={open.slice(4).split(",")} onClose={() => setOpen(null)} /> : <LookupDialog id={open} canEdit={can(session, "vehicles.edit")} onClose={() => setOpen(null)} />)}
      {batch && <Batch onClose={() => (setBatch(false), void hist.refetch())} />}
    </div>
  );
}

function LookupDialog({ id, canEdit, onClose }: { id: string; canEdit: boolean; onClose: () => void }) {
  const toast = useToast();
  const l = useQuery({ queryKey: ["vin-lookup", id], queryFn: () => get<Lookup>(`/api/vin-lookups/${id}`) });
  const dl = async (kind: "raw" | "csv") => {
    try {
      saveBlob(await apiBlob(`/api/vin-lookups/${id}/${kind}`), `nhtsa-${l.data?.vin}.${kind === "raw" ? "json" : "csv"}`);
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  const drive = async () => {
    try {
      await post(`/api/vin-lookups/${id}/drive`);
      toast("Queued for Google Drive");
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  return (
    <Modal
      open
      wide
      title="VIN lookup"
      onClose={onClose}
      footer={
        <>
          <Button onClick={() => dl("raw")} disabled={!l.data?.raw_response_id}>
            <FileJson className="size-4" /> Raw JSON
          </Button>
          <Button onClick={() => dl("csv")}>
            <Download className="size-4" /> CSV
          </Button>
          {canEdit && (
            <Button onClick={drive}>
              <UploadCloud className="size-4" /> Save to Drive
            </Button>
          )}
        </>
      }
    >
      {l.error ? <ErrorBox error={l.error} /> : !l.data ? <Spinner /> : (
        <div className="flex flex-col gap-4">
          <LookupSummary l={l.data} />
          <p className="text-[12px] text-text-3">
            {when(l.data.requested_at)} · {l.data.username ?? "system"} · HTTP {l.data.http_status ?? "—"} · {l.data.endpoint}
          </p>
          <details>
            <summary className="cursor-pointer font-medium">All {l.data.values.length} decoded values</summary>
            <dl className="mt-2 grid grid-cols-1 gap-x-6 sm:grid-cols-2">
              {l.data.values.map((v) => (
                <div key={v.key} className="flex justify-between gap-2 border-b border-border py-1 text-[13px]">
                  <dt className="text-text-2">{v.key}</dt>
                  <dd className="text-right">{v.value}{v.unit ? ` ${v.unit}` : ""}</dd>
                </div>
              ))}
            </dl>
          </details>
        </div>
      )}
    </Modal>
  );
}

function Compare({ ids, onClose }: { ids: string[]; onClose: () => void }) {
  const r = useQuery({ queryKey: ["vin-compare", ids], queryFn: () => get<[string, string | null, string | null][]>(`/api/vin-lookups/compare?older=${ids[0]}&newer=${ids[1]}`) });
  return (
    <Modal open wide title="Differences between two lookups" onClose={onClose}>
      {r.error ? <ErrorBox error={r.error} /> : !r.data ? <Spinner /> : r.data.length === 0 ? <p>The two lookups decoded the same values.</p> : (
        <table className="data">
          <thead>
            <tr><th>Value</th><th>First picked</th><th>Second picked</th></tr>
          </thead>
          <tbody>
            {r.data.map(([k, a, b]) => (
              <tr key={k}><td>{k}</td><td>{a ?? "—"}</td><td>{b ?? "—"}</td></tr>
            ))}
          </tbody>
        </table>
      )}
    </Modal>
  );
}

function Batch({ onClose }: { onClose: () => void }) {
  const toast = useToast();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [out, setOut] = useState<{ vin: string; lookup?: Lookup; error?: string }[] | null>(null);
  const run = async () => {
    const vins = [...new Set(text.toUpperCase().split(/[\s,;]+/).filter(Boolean))];
    setBusy(true);
    try {
      setOut(await post(`/api/vin-lookups/batch`, { vins }));
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal open wide title="Batch VIN lookup" onClose={onClose} footer={<Button variant="primary" busy={busy} onClick={run}>Look up</Button>}>
      <textarea className="field font-mono" rows={6} placeholder="One VIN per line (up to 50)" value={text} onChange={(e) => setText(e.target.value)} aria-label="VINs" />
      {out && (
        <ul className="mt-3 flex flex-col gap-1">
          {out.map((r) => (
            <li key={r.vin} className="flex flex-wrap gap-2">
              <span className="font-mono">{r.vin}</span>
              {r.lookup ? <><Badge tone={tone(r.lookup.status)}>{r.lookup.status}</Badge><span>{Object.values(r.lookup.proposed).slice(0, 4).join(" ")}</span></> : <Badge tone="red">{r.error}</Badge>}
            </li>
          ))}
        </ul>
      )}
    </Modal>
  );
}
