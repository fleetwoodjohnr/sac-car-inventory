// FTC Used Car Buyers Guide: the employee chooses and confirms the warranty terms every time;
// nothing is assumed. Preview, generate (versioned), print, and store the signed copy.

import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Eye, FileCheck2, FileText, Upload } from "lucide-react";
import { api, apiBlob, get, post, showPdf, type Doc } from "./api";
import { Badge, Button, Check, Notice, Select, TextInput, errText, useToast, when } from "./ui";

export type Terms = {
  language: string;
  version: string;
  dealer_warranty: string;
  labor_percent: number | null;
  parts_percent: number | null;
  coverage: { system: string; duration: string }[];
  manufacturer_warranty: boolean;
  manufacturer_used_warranty: boolean;
  other_used_warranty: boolean;
  service_contract: boolean;
  confirmed: boolean;
};

export const blankTerms = (language = "en"): Terms => ({
  language,
  version: "",
  dealer_warranty: "",
  labor_percent: null,
  parts_percent: null,
  coverage: [],
  manufacturer_warranty: false,
  manufacturer_used_warranty: false,
  other_used_warranty: false,
  service_contract: false,
  confirmed: false,
});

/** Only the fields that apply, so the server's consistency checks pass. */
export function cleanTerms(t: Terms): Terms {
  const dealer = t.dealer_warranty === "full" || t.dealer_warranty === "limited";
  return {
    ...t,
    labor_percent: t.dealer_warranty === "limited" ? t.labor_percent : null,
    parts_percent: t.dealer_warranty === "limited" ? t.parts_percent : null,
    coverage: dealer ? t.coverage.filter((c) => c.system.trim()) : [],
  };
}

export function TermsForm({ t, set }: { t: Terms; set: (t: Terms) => void }) {
  const dealer = t.dealer_warranty === "full" || t.dealer_warranty === "limited";
  const rows = dealer ? [...t.coverage, ...Array(Math.max(0, 4 - t.coverage.length)).fill({ system: "", duration: "" })].slice(0, 4) : [];
  const setRow = (i: number, k: "system" | "duration", v: string) => set({ ...t, coverage: rows.map((r, j) => (j === i ? { ...r, [k]: v } : r)), confirmed: false });
  const change = (p: Partial<Terms>) => set({ ...t, ...p, confirmed: false });
  return (
    <div className="flex flex-col gap-3">
      <div className="grid gap-3 sm:grid-cols-2">
        <Select label="Language" value={t.language} onChange={(v) => change({ language: v })} options={[["en", "English"], ["es", "Spanish (Español)"]]} hint="Use Spanish when the sale is conducted in Spanish." />
        <Select
          label="Form version"
          value={t.version}
          onChange={(v) => change({ version: v })}
          options={[["", "Choose…"], ["as_is", "As Is – No Dealer Warranty"], ["implied", "Implied Warranties Only"]]}
          hint="Use “Implied Warranties Only” if you don't disclaim implied warranties."
        />
      </div>
      <Select
        label="Dealer warranty"
        value={t.dealer_warranty}
        onChange={(v) => change({ dealer_warranty: v })}
        options={[["", "Choose…"], ["none", t.version === "implied" ? "None (implied warranties only)" : "None (sold as is)"], ["full", "Full warranty"], ["limited", "Limited warranty"]]}
      />
      {t.dealer_warranty === "limited" && (
        <div className="grid grid-cols-2 gap-3">
          <TextInput label="Dealer pays % of labor" inputMode="numeric" value={t.labor_percent?.toString() ?? ""} onChange={(v) => change({ labor_percent: v === "" ? null : Math.min(100, Number(v.replace(/\D/g, ""))) })} />
          <TextInput label="Dealer pays % of parts" inputMode="numeric" value={t.parts_percent?.toString() ?? ""} onChange={(v) => change({ parts_percent: v === "" ? null : Math.min(100, Number(v.replace(/\D/g, ""))) })} />
        </div>
      )}
      {dealer && (
        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1 text-[13px] font-medium text-text-2">Systems covered and duration</legend>
          {rows.map((r, i) => (
            <div key={i} className="grid grid-cols-2 gap-2">
              <input className="field" aria-label={`System ${i + 1}`} placeholder="e.g. Engine, transmission" value={r.system} onChange={(e) => setRow(i, "system", e.target.value)} />
              <input className="field" aria-label={`Duration ${i + 1}`} placeholder="e.g. 30 days or 1,000 miles" value={r.duration} onChange={(e) => setRow(i, "duration", e.target.value)} />
            </div>
          ))}
        </fieldset>
      )}
      <fieldset>
        <legend className="mb-1 text-[13px] font-medium text-text-2">Non-dealer warranties</legend>
        <Check label="Manufacturer's warranty still applies" checked={t.manufacturer_warranty} onChange={(v) => change({ manufacturer_warranty: v })} />
        <Check label="Manufacturer's used vehicle warranty applies" checked={t.manufacturer_used_warranty} onChange={(v) => change({ manufacturer_used_warranty: v })} />
        <Check label="Other used vehicle warranty applies" checked={t.other_used_warranty} onChange={(v) => change({ other_used_warranty: v })} />
        <Check label="Service contract available" checked={t.service_contract} onChange={(v) => change({ service_contract: v })} />
      </fieldset>
      <div className="rounded-lg border border-accent/30 bg-accent-soft p-3">
        <Check
          label="I confirm these warranty terms are correct for this vehicle."
          hint="Required every time. The app fills in the official FTC form; it doesn't decide what a sale must disclose."
          checked={t.confirmed}
          onChange={(v) => set({ ...t, confirmed: v })}
        />
      </div>
    </div>
  );
}

export function BuyersGuidePanel({ vehicleId, canGenerate }: { vehicleId: string; canGenerate: boolean }) {
  const qc = useQueryClient();
  const toast = useToast();
  const docs = useQuery({ queryKey: ["vehicle", vehicleId, "documents"], queryFn: () => get<{ documents: Doc[]; default_language: string }>(`/api/vehicles/${vehicleId}/documents`) });
  const [t, setT] = useState<Terms | null>(null);
  const [busy, setBusy] = useState("");
  const [signedLang, setSignedLang] = useState("en");
  const terms = t ?? blankTerms(docs.data?.default_language || "en");
  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["vehicle", vehicleId] });
    qc.invalidateQueries({ queryKey: ["vehicles"] });
  };
  const openDoc = (id: string, name: string) =>
    showPdf(() => apiBlob(`/api/documents/${id}`), () => post(`/api/documents/${id}/open`), name).catch((e) => toast(errText(e), "danger"));
  const preview = () =>
    showPdf(
      () => apiBlob(`/api/vehicles/${vehicleId}/buyers-guide/preview`, { body: cleanTerms(terms) }),
      () => post(`/api/vehicles/${vehicleId}/buyers-guide/preview/open`, cleanTerms(terms)),
      "buyers-guide-preview.pdf",
    ).catch((e) => toast(errText(e), "danger"));
  const generate = async () => {
    setBusy("gen");
    let doc: Doc | null = null;
    const make = async () => (doc ??= await api<Doc>(`/api/vehicles/${vehicleId}/buyers-guide`, { body: cleanTerms(terms) }));
    try {
      await showPdf(
        async () => apiBlob(`/api/documents/${(await make()).id}`),
        async () => post(`/api/documents/${(await make()).id}/open`),
        "buyers-guide.pdf",
      );
      if (doc) toast(`${(doc as Doc).file_name} saved`);
      setT(null);
      refresh();
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };
  const uploadSigned = async (f: File | undefined) => {
    if (!f) return;
    setBusy("signed");
    try {
      const fd = new FormData();
      fd.append("language", signedLang);
      fd.append("file", f, f.name);
      await api(`/api/vehicles/${vehicleId}/documents/signed`, { form: fd });
      toast("Signed copy saved");
      refresh();
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };
  const list = docs.data?.documents ?? [];
  return (
    <div className="flex flex-col gap-4">
      {list.length > 0 && (
        <ul className="flex flex-col gap-1.5">
          {list.map((d) => (
            <li key={d.id} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border px-3 py-2">
              <span className="flex items-center gap-2">
                {d.kind === "buyers_guide_signed" ? <FileCheck2 className="size-4 text-success" /> : <FileText className="size-4 text-text-3" />}
                <span>
                  <span className="font-medium">{d.file_name}</span>
                  <span className="block text-[12px] text-text-3">
                    {when(d.created_at)} {d.created_by && `· ${d.created_by}`} {d.drive_file_id ? "· in Google Drive" : ""}
                  </span>
                </span>
              </span>
              <Button size="sm" onClick={() => openDoc(d.id, d.file_name)}>
                Open to print
              </Button>
            </li>
          ))}
        </ul>
      )}
      {canGenerate && (
        <>
          <div className="rounded-xl border border-border p-4">
            <h3 className="mb-3 font-semibold">{list.some((d) => d.kind === "buyers_guide") ? "Make a new version" : "Make the Buyer's Guide"}</h3>
            <TermsForm t={terms} set={setT} />
            <div className="mt-3 flex flex-wrap gap-2">
              <Button disabled={!terms.confirmed} onClick={preview}>
                <Eye className="size-4" /> Preview
              </Button>
              <Button variant="primary" disabled={!terms.confirmed} busy={busy === "gen"} onClick={generate}>
                <FileText className="size-4" /> Save and open
              </Button>
            </div>
          </div>
          <div className="flex flex-wrap items-end gap-2">
            <Select label="Signed copy language" value={signedLang} onChange={setSignedLang} options={[["en", "English"], ["es", "Spanish"]]} />
            <label className="inline-flex h-10 cursor-pointer items-center gap-1.5 rounded-lg border border-border-strong bg-panel px-3.5 font-medium hover:bg-hover">
              <Upload className="size-4" /> {busy === "signed" ? "Saving…" : "Add signed copy (PDF or photo)"}
              <input type="file" accept="application/pdf,image/jpeg,image/png" capture="environment" className="sr-only" onChange={(e) => (void uploadSigned(e.target.files?.[0]), (e.target.value = ""))} />
            </label>
          </div>
        </>
      )}
      {list.length === 0 && !canGenerate && <Notice tone="warn">No Buyer's Guide yet.</Notice>}
      {list.some((d) => d.kind === "buyers_guide_signed") && <Badge tone="green">Signed copy on file</Badge>}
    </div>
  );
}
