import { useState } from "react";
import { Link } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { can, get, post, type Page, type Session, type Vehicle } from "../api";
import { Badge, Button, Card, Empty, ErrorBox, Notice, PageHeader, Spinner, errText, useToast, when } from "../ui";
import { TermsForm, blankTerms, cleanTerms, type Terms } from "../BuyersGuide";

type Template = { id: string; language: string; version: string; source_url: string; sha256: string; status: string; approved_at: string | null; created_at: string };

export default function Documents({ session }: { session: Session }) {
  const qc = useQueryClient();
  const toast = useToast();
  const missing = useQuery({ queryKey: ["vehicles", "no-guide"], queryFn: () => get<Page<Vehicle>>("/api/vehicles?missing_documents=true&per_page=200") });
  const tpl = useQuery({ queryKey: ["templates"], queryFn: () => get<Template[]>("/api/documents/templates") });
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [terms, setTerms] = useState<Terms>(blankTerms());
  const [busy, setBusy] = useState("");
  const [notes, setNotes] = useState<string[] | null>(null);
  const admin = can(session, "settings.manage");

  const batch = async () => {
    setBusy("batch");
    try {
      const r = await post<{ id: string; ok: boolean; error?: string }[]>("/api/buyers-guides/batch", { ids: [...picked], terms: cleanTerms(terms) });
      const bad = r.filter((x) => !x.ok);
      toast(bad.length ? `${r.length - bad.length} made; ${bad.length} failed: ${bad[0].error}` : `${r.length} Buyer's Guides made`, bad.length ? "danger" : "success");
      setPicked(new Set());
      setTerms(blankTerms(terms.language));
      qc.invalidateQueries({ queryKey: ["vehicles"] });
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };
  const check = async () => {
    setBusy("check");
    try {
      setNotes((await post<{ notes: string[] }>("/api/documents/templates/check")).notes);
      void tpl.refetch();
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };
  const approve = async (id: string) => {
    if (!confirm("Use this new FTC form from now on? Check it against ftc.gov first.")) return;
    try {
      await post(`/api/documents/templates/${id}/approve`);
      void tpl.refetch();
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  const items = missing.data?.items ?? [];
  return (
    <div className="mx-auto max-w-6xl">
      <PageHeader title="Buyer's Guides" subtitle="The FTC Used Car Buyers Guide, filled in from each vehicle. Make one for a single vehicle on its page, or several here." />
      <div className="mb-4">
        <Notice>
          The app fills in the official FTC form with the terms you choose; it doesn't decide what you must disclose. Virginia's Motor Vehicle Dealer Board lists its own forms (for example the Buyer's Order checklist MVDB-44 and the Rebuilt Vehicle Disclosure VSA 59) — check with the MVDB for what applies to each sale.
        </Notice>
      </div>
      <div className="grid gap-4 lg:grid-cols-2">
        <Card title={`Vehicles without a Buyer's Guide (${items.length})`}>
          <ErrorBox error={missing.error} />
          {missing.isLoading ? <Spinner /> : items.length === 0 ? <Empty title="Every vehicle has one" /> : (
            <ul className="flex max-h-[60vh] flex-col gap-1 overflow-auto">
              {items.map((v) => (
                <li key={v.id}>
                  <label className="flex items-center gap-2 rounded px-1 py-1 hover:bg-hover">
                    <input type="checkbox" checked={picked.has(v.id)} onChange={() => setPicked((s) => { const n = new Set(s); n.has(v.id) ? n.delete(v.id) : n.add(v.id); return n; })} />
                    <span className="flex-1">#{v.stock_number} {v.title}</span>
                    <Link to={`/vehicles/${v.id}`} className="text-[12px] text-text-3 hover:underline" onClick={(e) => e.stopPropagation()}>Open</Link>
                  </label>
                </li>
              ))}
            </ul>
          )}
        </Card>
        <Card title={`Terms for the ${picked.size} selected`}>
          <p className="mb-3 text-text-2">The same terms are used for every selected vehicle. Only batch vehicles that really share them.</p>
          <TermsForm t={terms} set={setTerms} />
          <Button className="mt-3" variant="primary" disabled={!terms.confirmed || picked.size === 0} busy={busy === "batch"} onClick={batch}>
            Make {picked.size} Buyer's Guide{picked.size === 1 ? "" : "s"}
          </Button>
        </Card>
      </div>
      <Card title="FTC form templates" className="mt-4" actions={admin && <Button size="sm" busy={busy === "check"} onClick={check}>Check ftc.gov for a new version</Button>}>
        {notes && <div className="mb-3"><Notice tone={notes.some((n) => /new|changed/i.test(n)) ? "warn" : "success"}>{notes.join(" ")}</Notice></div>}
        {tpl.isLoading ? <Spinner /> : (
          <table className="data">
            <thead><tr><th>Language</th><th>Status</th><th>Fingerprint</th><th>Added</th><th /></tr></thead>
            <tbody>
              {(tpl.data ?? []).map((t) => (
                <tr key={t.id}>
                  <td>{t.language === "es" ? "Spanish" : "English"}</td>
                  <td><Badge tone={t.status === "approved" ? "green" : t.status === "pending" ? "amber" : "gray"}>{t.status}</Badge></td>
                  <td className="font-mono text-[12px]" title={t.sha256}>{t.sha256.slice(0, 12)}…</td>
                  <td>{when(t.approved_at ?? t.created_at)}</td>
                  <td>{admin && t.status === "pending" && <Button size="sm" onClick={() => approve(t.id)}>Approve</Button>}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Card>
    </div>
  );
}
