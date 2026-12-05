import { useEffect, useMemo, useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, ArrowLeft, Archive, CheckCircle2, Copy, ExternalLink, Globe, RefreshCw, RotateCcw, ScanLine, Sparkles, Trash2 } from "lucide-react";
import { ApiError, api, can, get, post, put, type Detail, type Lookup, type Session, type Vehicle } from "../api";
import {
  Badge,
  Button,
  Card,
  ErrorBox,
  Modal,
  Notice,
  PageHeader,
  Spinner,
  StatusBadge,
  TextArea,
  TextInput,
  WEB,
  WebBadge,
  cx,
  day,
  errText,
  money,
  useToast,
  when,
} from "../ui";
import { VinScanner } from "../VinScanner";
import { PhotoManager } from "../Photos";
import { BuyersGuidePanel } from "../BuyersGuide";

export default function VehiclePage({ session }: { session: Session }) {
  const { id = "" } = useParams();
  return id === "new" ? <AddVehicle session={session} /> : <Editor key={id} id={id} session={session} />;
}

// ---------------------------------------------------------------- add by VIN

export function LookupSummary({ l }: { l: Lookup }) {
  const p = l.proposed;
  const tone = { ok: "green", cached: "green", warning: "amber", offline: "amber", error: "red" }[l.status] as "green" | "amber" | "red";
  return (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <Badge tone={tone}>{{ ok: "Decoded", cached: "Decoded (saved answer)", warning: "Decoded with warnings", offline: "Offline: last saved answer", error: "Not decoded" }[l.status] ?? l.status}</Badge>
        <span className="font-mono">{l.vin}</span>
      </div>
      {l.error_text && <Notice tone={l.status === "error" ? "danger" : "warn"}>{l.error_text}</Notice>}
      {l.suggested_vin && <Notice tone="warn">NHTSA suggests the VIN may be {l.suggested_vin}. Check the VIN plate.</Notice>}
      {Object.keys(p).length > 0 && (
        <dl className="grid grid-cols-2 gap-x-4 gap-y-1 sm:grid-cols-3">
          {Object.entries(p).map(([k, v]) => (
            <div key={k}>
              <dt className="text-[12px] text-text-3">{LABELS[k] ?? k}</dt>
              <dd className="font-medium">{String(v)}</dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  );
}

function AddVehicle({ session }: { session: Session }) {
  const nav = useNavigate();
  const toast = useToast();
  const [vin, setVin] = useState("");
  const [scan, setScan] = useState(false);
  const [lookup, setLookup] = useState<Lookup | null>(null);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState<unknown>(null);
  const [dupe, setDupe] = useState<Vehicle | null>(null);

  const decode = async (v = vin) => {
    const clean = v.trim().toUpperCase();
    setVin(clean);
    setScan(false);
    setBusy("lookup");
    setError(null);
    setDupe(null);
    try {
      const l = await get<Lookup>(`/api/vin/${encodeURIComponent(clean)}`);
      setLookup(l);
      const existing = await get<{ items: Vehicle[] }>(`/api/vehicles?view=all&q=${encodeURIComponent(l.vin)}`);
      setDupe(existing.items.find((x) => x.vin === l.vin && !x.deleted_at && x.status !== "sold") ?? null);
    } catch (e) {
      setError(e);
      setLookup(null);
    } finally {
      setBusy("");
    }
  };
  const create = async (withVin: boolean) => {
    setBusy("create");
    try {
      const body: Record<string, unknown> = {};
      if (withVin && lookup) {
        body.vin = lookup.vin;
        body.lookup_id = lookup.id;
        for (const [k, v] of Object.entries(lookup.proposed)) body[k] = k === "year" || k === "doors" ? Number(v) : String(v);
      } else if (vin) body.vin = vin;
      const v = await post<Vehicle>("/api/vehicles", body);
      toast(`Added as stock #${v.stock_number}`);
      nav(`/vehicles/${v.id}`, { replace: true });
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };
  if (!can(session, "vehicles.edit")) return <Notice tone="warn">Your account can't add vehicles.</Notice>;
  return (
    <div className="mx-auto max-w-3xl">
      <PageHeader title="Add vehicle" subtitle="Start with the VIN: scan the barcode or type it." />
      <Card>
        {scan ? (
          <VinScanner onVin={(v) => void decode(v)} onClose={() => setScan(false)} />
        ) : (
          <form
            className="flex flex-wrap items-end gap-2"
            onSubmit={(e) => {
              e.preventDefault();
              void decode();
            }}
          >
            <TextInput
              className="min-w-64 flex-1"
              label="VIN"
              value={vin}
              onChange={(v) => setVin(v.toUpperCase().replace(/[^A-Z0-9]/g, "").slice(0, 17))}
              autoCapitalize="characters"
              autoComplete="off"
              spellCheck={false}
              hint={`${vin.length}/17 characters. I, O and Q aren't used in VINs.`}
            />
            <Button type="submit" variant="primary" busy={busy === "lookup"} disabled={vin.length < 11}>
              Look up
            </Button>
            <Button onClick={() => setScan(true)}>
              <ScanLine className="size-4" /> Scan
            </Button>
          </form>
        )}
        {error ? <div className="mt-3"><ErrorBox error={error} /></div> : null}
        {lookup && (
          <div className="mt-4 flex flex-col gap-3">
            <LookupSummary l={lookup} />
            {dupe && (
              <Notice tone="danger">
                This VIN is already in inventory as <Link className="underline" to={`/vehicles/${dupe.id}`}>#{dupe.stock_number} {dupe.title}</Link>.
              </Notice>
            )}
            <div className="flex flex-wrap gap-2">
              <Button variant="primary" busy={busy === "create"} disabled={!!dupe || lookup.status === "error"} onClick={() => create(true)}>
                Add with these details
              </Button>
              <Button disabled={!!dupe} onClick={() => create(false)}>
                Add and enter details myself
              </Button>
            </div>
            <p className="text-[12px] text-text-3">Decoded details are marked unverified until someone checks them against the vehicle. Anything you change by hand is kept on later lookups.</p>
          </div>
        )}
        <div className="mt-4 border-t border-border pt-3">
          <Button variant="ghost" className="h-auto! py-2 text-left whitespace-normal!" onClick={() => create(false)} busy={busy === "create"}>
            No VIN or a pre-1981 vehicle? Add without decoding
          </Button>
        </div>
      </Card>
    </div>
  );
}

// ---------------------------------------------------------------- editor

const LABELS: Record<string, string> = {
  stock_number: "Stock number",
  vin: "VIN",
  year: "Year",
  make: "Make",
  model: "Model",
  trim: "Trim",
  vehicle_type: "Vehicle type",
  body_style: "Body style",
  mileage: "Mileage",
  exterior_color: "Exterior color",
  interior_color: "Interior color",
  transmission: "Transmission",
  drivetrain: "Drivetrain",
  engine: "Engine",
  fuel_type: "Fuel type",
  doors: "Doors",
  condition: "Condition",
  asking_price: "Asking price",
  purchase_price: "Purchase price",
  recon_cost: "Reconditioning cost",
  other_expenses: "Other expenses",
  notes: "Internal notes",
  listing_title: "Listing title",
  short_description: "Short description",
  description: "Description",
  promo_text: "Promotional text",
};
const NUMBERS = new Set(["year", "mileage", "doors"]);
const MONEY = new Set(["asking_price", "purchase_price", "recon_cost", "other_expenses"]);
const SPEC_FIELDS = ["stock_number", "vin", "year", "make", "model", "trim", "body_style", "vehicle_type", "doors", "mileage", "exterior_color", "interior_color", "engine", "transmission", "drivetrain", "fuel_type", "condition"];
const COST_FIELDS = ["purchase_price", "recon_cost", "other_expenses"];

type Form = Record<string, string>;
const toForm = (v: Vehicle, features: string[]): Form => {
  const f: Form = {};
  for (const k of Object.keys(LABELS)) {
    const x = (v as unknown as Record<string, unknown>)[k];
    f[k] = x === null || x === undefined ? "" : String(x);
  }
  f.features = features.join("\n");
  return f;
};

function Editor({ id, session }: { id: string; session: Session }) {
  const nav = useNavigate();
  const qc = useQueryClient();
  const toast = useToast();
  const q = useQuery({ queryKey: ["vehicle", id], queryFn: () => get<Detail>(`/api/vehicles/${id}`) });
  const [form, setForm] = useState<Form | null>(null);
  const [base, setBase] = useState<Form | null>(null);
  const [saving, setSaving] = useState(false);
  const [fieldErr, setFieldErr] = useState<Record<string, string>>({});
  const [sold, setSold] = useState(false);
  const [purge, setPurge] = useState(false);
  const [relookup, setRelookup] = useState(false);
  const edit = can(session, "vehicles.edit");
  const costs = can(session, "vehicles.costs");

  useEffect(() => {
    if (!q.data) return;
    const f = toForm(q.data.vehicle, q.data.features);
    // Keep unsaved edits when someone else's change arrives; only refresh untouched forms.
    setBase(f);
    setForm((cur) => (cur && base && JSON.stringify(cur) !== JSON.stringify(base) ? cur : f));
  }, [q.data]); // eslint-disable-line react-hooks/exhaustive-deps

  const dirty = useMemo(() => (form && base ? Object.keys(form).filter((k) => form[k] !== base[k]) : []), [form, base]);
  useEffect(() => {
    const h = (e: BeforeUnloadEvent) => {
      if (dirty.length) e.preventDefault();
    };
    addEventListener("beforeunload", h);
    return () => removeEventListener("beforeunload", h);
  }, [dirty.length]);

  if (q.isLoading || !form) return q.error ? <ErrorBox error={q.error} retry={q.refetch} /> : <Spinner />;
  const d = q.data!;
  const v = d.vehicle;
  const set = (k: string) => (val: string) => setForm((f) => ({ ...f!, [k]: val }));
  const refresh = () => {
    qc.invalidateQueries({ queryKey: ["vehicle", id] });
    qc.invalidateQueries({ queryKey: ["vehicles"] });
    qc.invalidateQueries({ queryKey: ["dashboard"] });
  };

  const save = async () => {
    setSaving(true);
    setFieldErr({});
    try {
      const body: Record<string, unknown> = { revision: v.revision };
      for (const k of dirty) {
        if (k === "features") body.features = form.features.split("\n").map((s) => s.trim()).filter(Boolean);
        else if (NUMBERS.has(k)) body[k] = form[k].trim() === "" ? null : Number(form[k].replace(/[^\d]/g, ""));
        else if (MONEY.has(k)) body[k] = form[k].trim() === "" ? null : form[k];
        else body[k] = form[k];
      }
      await put(`/api/vehicles/${id}`, body);
      toast("Saved");
      setForm(null);
      refresh();
    } catch (e) {
      if (e instanceof ApiError && e.field) setFieldErr({ [e.field]: e.message });
      if (e instanceof ApiError && e.status === 409 && e.message.includes("changed")) toast("Someone else changed this vehicle. Your edits are still here; reload to see theirs.", "danger");
      else toast(errText(e), "danger");
    } finally {
      setSaving(false);
    }
  };
  const action = async (path: string, body: unknown = {}, msg = "Done") => {
    try {
      await post(`/api/vehicles/${id}/${path}`, body);
      toast(msg);
      refresh();
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  const describe = async () => {
    try {
      const r = await post<{ description: string }>(`/api/vehicles/${id}/description`);
      set("description")(r.description);
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  const input = (k: string, extra: { placeholder?: string; hint?: string; className?: string; autoCapitalize?: string; spellCheck?: boolean } = {}) => (
    <TextInput
      key={k}
      label={LABELS[k]}
      value={form[k]}
      onChange={set(k)}
      disabled={!edit || (COST_FIELDS.includes(k) && !costs)}
      error={fieldErr[k]}
      inputMode={NUMBERS.has(k) || MONEY.has(k) ? "decimal" : undefined}
      hint={d.specifications.length > 0 && d.overrides.some((o) => o.field === k) ? "Changed by hand; kept on later VIN lookups." : undefined}
      {...extra}
    />
  );
  const ws = WEB[v.web_state];

  return (
    <div className="mx-auto max-w-6xl pb-24">
      <div className="no-print mb-2">
        <Button variant="ghost" size="sm" onClick={() => nav(-1)}>
          <ArrowLeft className="size-4" /> Back
        </Button>
      </div>
      <PageHeader
        title={v.title || "Untitled vehicle"}
        subtitle={
          <span className="flex flex-wrap items-center gap-2">
            <span>#{v.stock_number}</span>
            <StatusBadge status={v.status} />
            <WebBadge state={v.web_state} />
            {v.archived_at && <Badge tone="gray">Archived</Badge>}
            {v.deleted_at && <Badge tone="red">Deleted</Badge>}
            <span className="text-text-3">
              {v.days_in_inventory} day{v.days_in_inventory === 1 ? "" : "s"} in stock
            </span>
          </span>
        }
        actions={
          edit && (
            <>
              {v.status !== "sold" && !v.archived_at && !v.deleted_at && (
                <>
                  {v.status !== "available" && <Button onClick={() => action("status", { status: "available", note: "" }, "Marked available")}>Mark available</Button>}
                  {v.status !== "reserved" && v.status !== "draft" && <Button onClick={() => action("status", { status: "reserved", note: "" }, "Marked reserved")}>Reserve</Button>}
                  <Button onClick={() => setSold(true)}>Mark sold</Button>
                </>
              )}
              {v.status === "sold" && <Button onClick={() => action("status", { status: "available", note: "Relisted" }, "Back in inventory")}>Relist</Button>}
              <Button
                onClick={async () => {
                  try {
                    const c = await post<Vehicle>(`/api/vehicles/${id}/duplicate`);
                    nav(`/vehicles/${c.id}`);
                  } catch (e) {
                    toast(errText(e), "danger");
                  }
                }}
              >
                <Copy className="size-4" /> Duplicate
              </Button>
            </>
          )
        }
      />

      <div className="grid gap-4 lg:grid-cols-3">
        <div className="flex flex-col gap-4 lg:col-span-2">
          <Card title="Photos">
            <PhotoManager vehicleId={id} photos={d.photos} canEdit={edit && !v.deleted_at} />
          </Card>
          <Card
            title="Vehicle details"
            actions={
              edit &&
              v.vin && (
                <Button size="sm" onClick={() => setRelookup(true)}>
                  <RefreshCw className="size-3.5" /> Look up VIN again
                </Button>
              )
            }
          >
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">{SPEC_FIELDS.map((k) => input(k, k === "vin" ? { autoCapitalize: "characters", spellCheck: false } : {}))}</div>
          </Card>
          <Card title="Website listing" actions={edit && <Button size="sm" onClick={describe}><Sparkles className="size-3.5" /> Write description from the facts</Button>}>
            <div className="flex flex-col gap-3">
              {input("listing_title", { placeholder: v.title, hint: "Leave empty to use Year Make Model Trim." })}
              <TextArea label="Description" value={form.description} onChange={set("description")} rows={6} />
              <TextArea label="Features (one per line)" value={form.features} onChange={set("features")} rows={4} hint="Added to the website description as “Features: …”." />
              <TextArea label={LABELS.short_description} value={form.short_description} onChange={set("short_description")} rows={2} />
              <TextArea label={LABELS.promo_text} value={form.promo_text} onChange={set("promo_text")} rows={2} />
            </div>
          </Card>
          <Card title="Buyer's Guide">
            <BuyersGuidePanel vehicleId={id} canGenerate={can(session, "documents.generate") && !v.deleted_at} />
          </Card>
          <Specs d={d} id={id} canEdit={edit} onChanged={refresh} />
          <Safety d={d} id={id} canEdit={edit} onChanged={refresh} />
        </div>

        <div className="flex flex-col gap-4">
          <Card title="Price">
            <div className="flex flex-col gap-3">
              {input("asking_price", { placeholder: "e.g. 12995" })}
              {costs ? (
                <>
                  {COST_FIELDS.map((k) => input(k))}
                  <dl className="grid grid-cols-2 gap-y-1 rounded-lg bg-panel-2 p-3 text-[13px]">
                    <dt className="text-text-2">Total investment</dt>
                    <dd className="tabular text-right font-medium">{money(v.total_investment)}</dd>
                    <dt className="text-text-2">Estimated gross</dt>
                    <dd className="tabular text-right font-medium">{money(v.estimated_gross)}</dd>
                    {v.sold_price && (
                      <>
                        <dt className="text-text-2">Sold for</dt>
                        <dd className="tabular text-right font-medium">{money(v.sold_price)}</dd>
                      </>
                    )}
                  </dl>
                  <TextArea label={LABELS.notes} value={form.notes} onChange={set("notes")} rows={3} hint="Private. Never published." />
                </>
              ) : (
                <p className="text-[12px] text-text-3">Costs and notes are visible to managers only.</p>
              )}
            </div>
          </Card>
          <Card title="Website">
            <div className="flex flex-col gap-3">
              <div>
                <WebBadge state={v.web_state} />
                <p className="mt-1 text-[13px] text-text-2">{ws?.[2]}</p>
                {v.web_error && <Notice tone="danger">{v.web_error}</Notice>}
              </div>
              {d.publish_problems.length > 0 && (
                <Notice tone="warn">
                  <p className="font-medium">Before this can be listed:</p>
                  <ul className="ml-4 list-disc">
                    {d.publish_problems.map((p) => (
                      <li key={p}>{p}</li>
                    ))}
                  </ul>
                </Notice>
              )}
              {can(session, "vehicles.publish") && !v.archived_at && !v.deleted_at && (
                <div className="flex flex-wrap gap-2">
                  {v.published ? (
                    <Button onClick={() => action("publish", { on: false }, "Taken off the website")}>Unpublish</Button>
                  ) : (
                    <Button variant="primary" disabled={d.publish_problems.length > 0 || v.status === "sold"} onClick={() => action("publish", { on: true }, "Publishing; it goes to the website when photos finish uploading")}>
                      <Globe className="size-4" /> Publish
                    </Button>
                  )}
                  <Button onClick={() => action("sync", {}, "Queued for sync")}>
                    <RefreshCw className="size-4" /> Sync now
                  </Button>
                  {v.web_state === "awaiting_refresh" && (
                    <Button onClick={() => action("confirm-live", {}, "Marked as live")}>
                      <CheckCircle2 className="size-4" /> I see it on the site
                    </Button>
                  )}
                </div>
              )}
              <WebsiteLink />
              <dl className="grid grid-cols-2 gap-y-1 text-[13px]">
                <dt className="text-text-2">Last synced</dt>
                <dd className="text-right">{when(v.synced_at)}</dd>
                <dt className="text-text-2">Verified live</dt>
                <dd className="text-right">{when(v.verified_live_at)}</dd>
                <dt className="text-text-2">Photos online</dt>
                <dd className="text-right">
                  {v.online_photo_count} of {v.photo_count}
                </dd>
              </dl>
            </div>
          </Card>
          <Card title="History">
            <History d={d} costs={costs} />
          </Card>
          {can(session, "vehicles.archive") && (
            <Card title="Archive or delete">
              <div className="flex flex-col gap-2">
                {v.archived_at || v.deleted_at ? (
                  <Button onClick={() => action("restore", {}, "Restored")}>
                    <RotateCcw className="size-4" /> Restore
                  </Button>
                ) : (
                  <>
                    <Button onClick={() => action("archive", {}, "Archived")}>
                      <Archive className="size-4" /> Archive (keep records)
                    </Button>
                    <Button onClick={() => confirm("Delete this vehicle? It's removed from the website and kept for 30 days in case you change your mind.") && action("delete", {}, "Deleted")}>
                      <Trash2 className="size-4" /> Delete
                    </Button>
                  </>
                )}
                {v.deleted_at && can(session, "vehicles.purge") && (
                  <Button variant="danger" onClick={() => setPurge(true)}>
                    Erase permanently…
                  </Button>
                )}
                <p className="text-[12px] text-text-3">Added {day(v.created_at)}. In stock since {day(v.in_stock_since)}.</p>
              </div>
            </Card>
          )}
        </div>
      </div>

      {edit && dirty.length > 0 && (
        <div className="no-print fixed inset-x-0 bottom-0 z-30 border-t border-border bg-panel/95 px-4 py-3 backdrop-blur lg:left-60">
          <div className="mx-auto flex max-w-6xl items-center justify-between gap-2">
            <span className="text-text-2">
              {dirty.length} unsaved change{dirty.length === 1 ? "" : "s"}
            </span>
            <div className="flex gap-2">
              <Button onClick={() => setForm(base)}>Discard</Button>
              <Button variant="primary" busy={saving} onClick={save}>
                Save changes
              </Button>
            </div>
          </div>
        </div>
      )}
      {sold && <SoldDialog v={v} costs={costs} onClose={() => setSold(false)} onDone={refresh} />}
      {purge && <PurgeDialog v={v} onClose={() => setPurge(false)} />}
      {relookup && <RelookupDialog v={v} onClose={() => setRelookup(false)} onDone={refresh} />}
    </div>
  );
}

function WebsiteLink() {
  const s = useQuery({ queryKey: ["settings"], queryFn: () => get<{ website: { inventory_url: string; site_url: string } }>("/api/settings") });
  const url = s.data?.website.inventory_url || s.data?.website.site_url;
  return url ? (
    <a href={url} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1 text-[13px] text-accent-ink hover:underline">
      Open the website inventory page <ExternalLink className="size-3.5" />
    </a>
  ) : null;
}

/** NHTSA writes recall dates day first ("27/06/2019"). */
function nhtsaDay(s?: string) {
  const m = s?.match(/^(\d{2})\/(\d{2})\/(\d{4})$/);
  return m ? new Date(+m[3], +m[2] - 1, +m[1]).toLocaleDateString() : (s ?? "");
}

/** NHTSA recalls and crash-test ratings for the vehicle's year, make and model. */
function Safety({ d, id, canEdit, onChanged }: { d: Detail; id: string; canEdit: boolean; onChanged: () => void }) {
  const toast = useToast();
  const [busy, setBusy] = useState(false);
  const n = d.nhtsa;
  const v = d.vehicle;
  if (!n && !(v.year && v.make && v.model)) return null;
  const lookUp = async () => {
    setBusy(true);
    try {
      const r = await post<{ message: string }>(`/api/vehicles/${id}/nhtsa`);
      toast(r.message);
      onChanged();
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy(false);
    }
  };
  // Older cars (before 2011) have driver-side scores but no overall ones.
  const stars = (...s: (string | undefined)[]) => {
    const n = s.find((x) => x && /^\d$/.test(x));
    return n ? `${n} ★` : "Not rated";
  };
  return (
    <Card
      title="Recalls and safety ratings (NHTSA)"
      actions={
        canEdit && (
          <Button size="sm" busy={busy} onClick={lookUp}>
            <RefreshCw className="size-3.5" /> {n ? "Check again" : "Look up"}
          </Button>
        )
      }
    >
      {!n ? (
        <p className="text-text-2">Not looked up yet. The app does this by itself when it's online.</p>
      ) : (
        <div className="flex flex-col gap-3 text-[13px]">
          {n.ratings.length === 0 ? (
            <p className="text-text-2">NHTSA has no crash-test ratings for this year, make and model.</p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full">
                <thead>
                  <tr className="text-left text-text-3">
                    <th className="pr-2 font-normal">Version</th>
                    <th className="pr-2 font-normal">Overall</th>
                    <th className="pr-2 font-normal">Front</th>
                    <th className="pr-2 font-normal">Side</th>
                    <th className="font-normal">Rollover</th>
                  </tr>
                </thead>
                <tbody>
                  {n.ratings.map((r) => (
                    <tr key={r.VehicleId} className="border-t border-border">
                      <td className="py-1 pr-2">{r.VehicleDescription}</td>
                      <td className="pr-2 font-medium">{stars(r.OverallRating)}</td>
                      <td className="pr-2">{stars(r.OverallFrontCrashRating, r.FrontCrashDriversideRating)}</td>
                      <td className="pr-2">{stars(r.OverallSideCrashRating, r.SideCrashDriversideRating)}</td>
                      <td>{stars(r.RolloverRating, r.RolloverRating2)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <p className="font-medium">
            {n.recalls.length === 0 ? "No recalls for this year, make and model." : `${n.recalls.length} recall${n.recalls.length === 1 ? "" : "s"} for this year, make and model`}
          </p>
          {n.recalls.map((r) => (
            <details key={r.NHTSACampaignNumber} className="rounded-md border border-border p-2">
              <summary className="cursor-pointer">
                <strong>{r.NHTSACampaignNumber}</strong> · {nhtsaDay(r.ReportReceivedDate)} · {r.Component}{" "}
                {(r.parkIt || r.parkOutSide) && <Badge tone="red">{r.parkIt ? "Do not drive" : "Park outside"}</Badge>}
              </summary>
              {r.Summary && <p className="mt-1">{r.Summary}</p>}
              {r.Consequence && (
                <p className="mt-1">
                  <span className="text-text-3">Risk: </span>
                  {r.Consequence}
                </p>
              )}
              {r.Remedy && (
                <p className="mt-1">
                  <span className="text-text-3">Remedy: </span>
                  {r.Remedy}
                </p>
              )}
            </details>
          ))}
          {n.recalls.length > 0 && (
            <p className="text-text-3">
              Whether this car's recalls were repaired depends on its VIN: check it at{" "}
              <a className="text-accent-ink underline" target="_blank" rel="noreferrer" href="https://www.nhtsa.gov/recalls">
                nhtsa.gov/recalls <ExternalLink className="inline size-3" />
              </a>
              .
            </p>
          )}
          <p className="text-[12px] text-text-3">Checked {day(n.fetched_at)}.</p>
        </div>
      )}
    </Card>
  );
}

function Specs({ d, id, canEdit, onChanged }: { d: Detail; id: string; canEdit: boolean; onChanged: () => void }) {
  const toast = useToast();
  const unverified = d.specifications.some((s) => s.source === "nhtsa" && !s.verified);
  const verify = async () => {
    try {
      await post(`/api/vehicles/${id}/verify-specs`);
      toast("Specifications marked as checked");
      onChanged();
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  const clear = async (field: string) => {
    try {
      await api(`/api/vehicles/${id}/overrides/${field}`, { method: "DELETE" });
      onChanged();
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  // Hand edits only matter once there is something decoded to differ from.
  if (!d.specifications.length) return null;
  return (
    <Card
      title="Specifications (NHTSA)"
      actions={
        canEdit &&
        unverified && (
          <Button size="sm" onClick={verify}>
            <CheckCircle2 className="size-3.5" /> I checked these against the vehicle
          </Button>
        )
      }
    >
      {unverified && (
        <div className="mb-3">
          <Notice tone="warn">
            <AlertTriangle className="mr-1 inline size-4" />
            Decoded from the VIN and not yet checked. Decoders can be wrong about trim and options.
          </Notice>
        </div>
      )}
      <dl className="grid grid-cols-1 gap-x-6 gap-y-1 sm:grid-cols-2">
        {d.specifications.map((s) => (
          <div key={s.key} className="flex justify-between gap-2 border-b border-border py-1 text-[13px]">
            <dt className="text-text-2">{s.key}</dt>
            <dd className="text-right">
              {s.value}
              {s.unit ? ` ${s.unit}` : ""}
            </dd>
          </div>
        ))}
      </dl>
      {d.overrides.length > 0 && (
        <div className="mt-3">
          <p className="mb-1 font-medium">Changed by hand</p>
          <ul className="flex flex-col gap-1 text-[13px]">
            {d.overrides.map((o) => (
              <li key={o.field} className="flex items-center justify-between gap-2">
                <span>
                  {LABELS[o.field] ?? o.field}: <strong>{o.value}</strong> <span className="text-text-3">({o.by ?? "someone"}, {day(o.at)})</span>
                </span>
                {canEdit && (
                  <Button size="sm" variant="ghost" onClick={() => clear(o.field)}>
                    Use decoded value
                  </Button>
                )}
              </li>
            ))}
          </ul>
        </div>
      )}
    </Card>
  );
}

function History({ d, costs }: { d: Detail; costs: boolean }) {
  const items = [
    ...d.status_history.map((h) => ({ at: h.changed_at, text: `${h.old_status ?? "new"} → ${h.new_status}${h.note ? ` (${h.note})` : ""}`, by: h.by })),
    ...(costs ? d.price_history.map((h) => ({ at: h.changed_at, text: `Price ${money(h.old_price)} → ${money(h.new_price)}`, by: h.by })) : []),
  ].sort((a, b) => b.at.localeCompare(a.at));
  if (!items.length) return <p className="text-text-2">No changes yet.</p>;
  return (
    <ul className="flex flex-col gap-1.5 text-[13px]">
      {items.slice(0, 30).map((h, i) => (
        <li key={i}>
          <div>{h.text}</div>
          <div className="text-text-3">
            {when(h.at)}
            {h.by ? ` · ${h.by}` : ""}
          </div>
        </li>
      ))}
    </ul>
  );
}

function SoldDialog({ v, costs, onClose, onDone }: { v: Vehicle; costs: boolean; onClose: () => void; onDone: () => void }) {
  const toast = useToast();
  const [price, setPrice] = useState(v.asking_price ?? "");
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const go = async () => {
    setBusy(true);
    try {
      await post(`/api/vehicles/${v.id}/status`, { status: "sold", note, ...(costs && price ? { sold_price: price } : {}) });
      toast("Marked sold. It's taken off the website.");
      onDone();
      onClose();
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      open
      title={`Mark #${v.stock_number} sold`}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" busy={busy} onClick={go}>
            Mark sold
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        {costs && <TextInput label="Sold price" value={price} onChange={setPrice} inputMode="decimal" />}
        <TextInput label="Note (optional)" value={note} onChange={setNote} />
        <p className="text-text-2">The listing is removed from the website automatically.</p>
      </div>
    </Modal>
  );
}

function PurgeDialog({ v, onClose }: { v: Vehicle; onClose: () => void }) {
  const nav = useNavigate();
  const toast = useToast();
  const [stock, setStock] = useState("");
  const go = async () => {
    try {
      await post(`/api/vehicles/${v.id}/purge`, { confirm_stock: stock });
      toast("Erased");
      nav("/inventory");
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  return (
    <Modal
      open
      title="Erase permanently"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="danger" disabled={stock.trim().toUpperCase() !== v.stock_number.toUpperCase()} onClick={go}>
            Erase forever
          </Button>
        </>
      }
    >
      <p className="mb-3">This removes the vehicle, its photos and documents from this computer. It can't be undone (except from a backup). Vehicles with a signed Buyer's Guide can't be erased.</p>
      <TextInput label={`Type the stock number (${v.stock_number}) to confirm`} value={stock} onChange={setStock} />
    </Modal>
  );
}

function RelookupDialog({ v, onClose, onDone }: { v: Vehicle; onClose: () => void; onDone: () => void }) {
  const toast = useToast();
  const [l, setL] = useState<Lookup | null>(null);
  const [err, setErr] = useState<unknown>(null);
  useEffect(() => {
    get<Lookup>(`/api/vin/${v.vin}?vehicle_id=${v.id}&refresh=true`).then(setL, setErr);
  }, [v.vin, v.id]);
  const apply = async () => {
    try {
      const r = await post<{ changed: string[] }>(`/api/vin-lookups/${l!.id}/apply`, { vehicle_id: v.id });
      toast(r.changed.length ? `Updated: ${r.changed.map((c) => LABELS[c] ?? c).join(", ")}` : "Nothing to change");
      onDone();
      onClose();
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  return (
    <Modal
      open
      wide
      title="Look up VIN again"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Close</Button>
          <Button variant="primary" disabled={!l || l.status === "error"} onClick={apply}>
            Apply decoded values
          </Button>
        </>
      }
    >
      {err ? <ErrorBox error={err} /> : !l ? <Spinner label="Asking NHTSA…" /> : <LookupSummary l={l} />}
      <p className={cx("mt-3 text-[12px] text-text-3")}>Values you changed by hand are never replaced.</p>
    </Modal>
  );
}

