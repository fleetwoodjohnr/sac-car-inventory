import { useMemo, useState } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Download, Grid3x3, ImageOff, List, Plus, Search, Upload } from "lucide-react";
import { apiBlob, can, get, post, qs, saveBlob, type Page, type Session, type Vehicle } from "../api";
import { Badge, Button, Empty, ErrorBox, PageHeader, Select, Spinner, StatusBadge, WEB, WebBadge, cx, errText, miles, money, useToast } from "../ui";

type Facets = { makes: string[]; models: string[]; body_styles: string[]; years: number[] };

export function Thumb({ v, className }: { v: Pick<Vehicle, "main_photo_id" | "title">; className?: string }) {
  return v.main_photo_id ? (
    <img src={`/api/photos/${v.main_photo_id}/web`} alt="" loading="lazy" className={cx("rounded-md bg-hover object-cover", className)} />
  ) : (
    <div className={cx("flex items-center justify-center rounded-md bg-hover text-text-3", className)} aria-hidden>
      <ImageOff className="size-5" />
    </div>
  );
}

export default function Inventory({ session, view }: { session: Session; view: "active" | "sold" | "archived" }) {
  const [params, setParams] = useSearchParams();
  const nav = useNavigate();
  const qc = useQueryClient();
  const toast = useToast();
  const [mode, setMode] = useState<"table" | "cards">(() => (localStorage.getItem("inv-view") as "table" | "cards") ?? (matchMedia("(max-width: 700px)").matches ? "cards" : "table"));
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const f = Object.fromEntries(params.entries());
  const set = (k: string, v: string) => {
    const p = new URLSearchParams(params);
    if (v) p.set(k, v);
    else p.delete(k);
    if (k !== "page") p.delete("page");
    setParams(p, { replace: true });
  };
  const filter = useMemo(
    () => ({
      view: f.view_all ? "all" : view,
      q: f.q,
      status: f.status,
      make: f.make,
      body_style: f.body_style,
      price_min: f.price_min,
      price_max: f.price_max,
      web_state: f.web_state,
      missing_photos: f.missing_photos ? true : undefined,
      missing_documents: f.missing_documents ? true : undefined,
      sort: f.sort ?? (view === "sold" ? "sold" : "updated"),
      dir: f.dir,
      page: f.page ?? 1,
      per_page: 50,
    }),
    [params, view], // eslint-disable-line react-hooks/exhaustive-deps
  );
  const list = useQuery({ queryKey: ["vehicles", filter], queryFn: () => get<Page<Vehicle>>(`/api/vehicles${qs(filter)}`) });
  const facets = useQuery({ queryKey: ["vehicles", "facets"], queryFn: () => get<Facets>("/api/vehicles/facets") });
  const items = list.data?.items ?? [];
  const pages = list.data ? Math.max(1, Math.ceil(list.data.total / list.data.per_page)) : 1;

  const bulk = async (action: string, value = "") => {
    setBusy(true);
    try {
      const r = await post<{ id: string; ok: boolean; error: string | null }[]>("/api/vehicles/bulk", { ids: [...picked], action, value });
      const bad = r.filter((x) => !x.ok);
      toast(bad.length ? `${r.length - bad.length} done, ${bad.length} not changed: ${bad[0].error}` : `${r.length} vehicle(s) updated`, bad.length ? "danger" : "success");
      setPicked(new Set());
      qc.invalidateQueries({ queryKey: ["vehicles"] });
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy(false);
    }
  };
  const exportAs = async (format: string) => {
    try {
      const ids = picked.size ? [...picked].join(",") : undefined;
      const b = await apiBlob(`/api/export${qs({ ...filter, page: undefined, per_page: undefined, format, ids })}`);
      saveBlob(b, `inventory-${new Date().toISOString().slice(0, 10)}.${format}`);
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  const toggle = (id: string) =>
    setPicked((s) => {
      const n = new Set(s);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });
  const setModeSaved = (m: "table" | "cards") => {
    localStorage.setItem("inv-view", m);
    setMode(m);
  };
  const title = { active: "Inventory", sold: "Sold vehicles", archived: "Archived vehicles" }[view];

  return (
    <div className="mx-auto max-w-[1400px]">
      <PageHeader
        title={title}
        subtitle={list.data ? `${list.data.total} vehicle${list.data.total === 1 ? "" : "s"}` : undefined}
        actions={
          <>
            <Button onClick={() => exportAs("csv")} title="Export the vehicles shown (or the ones you ticked)">
              <Download className="size-4" /> CSV
            </Button>
            <Button onClick={() => exportAs("xlsx")}>
              <Download className="size-4" /> Excel
            </Button>
            {view === "active" && can(session, "vehicles.edit") && (
              <Link to="/import">
                <Button>
                  <Upload className="size-4" /> Import
                </Button>
              </Link>
            )}
            {view === "active" && can(session, "vehicles.edit") && (
              <Link to="/vehicles/new">
                <Button variant="primary">
                  <Plus className="size-4" /> Add vehicle
                </Button>
              </Link>
            )}
          </>
        }
      />
      <div className="no-print mb-3 grid grid-cols-2 gap-2 md:grid-cols-4 xl:grid-cols-7">
        <div className="col-span-2 flex flex-col gap-1">
          <label htmlFor="inv-q" className="text-[13px] font-medium text-text-2">
            Search
          </label>
          <div className="relative">
            <Search className="pointer-events-none absolute top-3 left-2.5 size-4 text-text-3" aria-hidden />
            <input id="inv-q" className="field pl-8" placeholder="Stock, VIN, make, model, color…" defaultValue={f.q ?? ""} onChange={(e) => set("q", e.target.value)} />
          </div>
        </div>
        {view === "active" && <Select label="Status" value={f.status ?? ""} onChange={(v) => set("status", v)} options={[["", "Any"], ["draft", "Draft"], ["available", "Available"], ["reserved", "Reserved"]]} />}
        <Select label="Make" value={f.make ?? ""} onChange={(v) => set("make", v)} options={[["", "Any"], ...(facets.data?.makes ?? []).map((m) => [m, m] as [string, string])]} />
        <Select label="Body style" value={f.body_style ?? ""} onChange={(v) => set("body_style", v)} options={[["", "Any"], ...(facets.data?.body_styles ?? []).map((m) => [m, m] as [string, string])]} />
        <Select label="Website" value={f.web_state ?? ""} onChange={(v) => set("web_state", v)} options={[["", "Any"], ...Object.entries(WEB).map(([k, [l]]) => [k, l] as [string, string])]} />
        <Select
          label="Sort"
          value={`${filter.sort}:${f.dir ?? ""}`}
          onChange={(v) => {
            const [s, d] = v.split(":");
            const p = new URLSearchParams(params);
            p.set("sort", s);
            if (d) p.set("dir", d);
            else p.delete("dir");
            setParams(p, { replace: true });
          }}
          options={[
            ["updated:", "Recently changed"],
            ["days:desc", "Longest in stock"],
            ["price:asc", "Price, low to high"],
            ["price:desc", "Price, high to low"],
            ["year:desc", "Newest year"],
            ["mileage:asc", "Lowest miles"],
            ["stock:asc", "Stock number"],
            ...(view === "sold" ? [["sold:", "Recently sold"] as [string, string]] : []),
          ]}
        />
      </div>
      <div className="no-print mb-3 flex flex-wrap items-center gap-2">
        {[
          ["missing_photos", "No photos"],
          ["missing_documents", "No Buyer's Guide"],
        ].map(([k, l]) => (
          <button key={k} onClick={() => set(k, f[k] ? "" : "1")} className={cx("rounded-full border px-3 py-1 text-[13px]", f[k] ? "border-accent bg-accent-soft text-accent-ink" : "border-border-strong")}>
            {l}
          </button>
        ))}
        {view === "active" && (
          <Link to="/archived" className="text-[13px] text-text-2 hover:underline">
            Archived vehicles
          </Link>
        )}
        <div className="ml-auto flex gap-1" role="group" aria-label="View">
          <Button size="sm" variant={mode === "table" ? "secondary" : "ghost"} aria-pressed={mode === "table"} onClick={() => setModeSaved("table")}>
            <List className="size-4" /> Table
          </Button>
          <Button size="sm" variant={mode === "cards" ? "secondary" : "ghost"} aria-pressed={mode === "cards"} onClick={() => setModeSaved("cards")}>
            <Grid3x3 className="size-4" /> Cards
          </Button>
        </div>
      </div>
      {picked.size > 0 && (
        <div className="no-print sticky top-0 z-10 mb-3 flex flex-wrap items-center gap-2 rounded-lg border border-accent/30 bg-accent-soft px-3 py-2">
          <span className="font-medium">{picked.size} selected</span>
          {can(session, "vehicles.publish") && view === "active" && (
            <>
              <Button size="sm" busy={busy} onClick={() => bulk("publish")}>
                Publish
              </Button>
              <Button size="sm" busy={busy} onClick={() => bulk("unpublish")}>
                Unpublish
              </Button>
            </>
          )}
          {can(session, "vehicles.edit") && view === "active" && (
            <>
              <Button size="sm" busy={busy} onClick={() => bulk("status", "available")}>
                Mark available
              </Button>
              <Button size="sm" busy={busy} onClick={() => bulk("status", "reserved")}>
                Mark reserved
              </Button>
            </>
          )}
          {can(session, "vehicles.archive") &&
            (view === "archived" ? (
              <Button size="sm" busy={busy} onClick={() => bulk("restore")}>
                Restore
              </Button>
            ) : (
              <Button size="sm" busy={busy} onClick={() => bulk("archive")}>
                Archive
              </Button>
            ))}
          <Button size="sm" variant="ghost" onClick={() => setPicked(new Set())}>
            Clear
          </Button>
        </div>
      )}
      <ErrorBox error={list.error} retry={list.refetch} />
      {list.isLoading ? (
        <Spinner />
      ) : items.length === 0 ? (
        <Empty title="No vehicles match">Try clearing a filter{view === "active" && can(session, "vehicles.edit") ? ", or add a vehicle" : ""}.</Empty>
      ) : mode === "table" ? (
        <div className="overflow-auto rounded-xl border border-border bg-panel">
          <table className="data">
            <thead>
              <tr>
                <th className="w-8">
                  <input
                    type="checkbox"
                    aria-label="Select all on this page"
                    checked={items.every((v) => picked.has(v.id))}
                    onChange={(e) => setPicked(e.target.checked ? new Set(items.map((v) => v.id)) : new Set())}
                  />
                </th>
                <th>Vehicle</th>
                <th>Stock</th>
                <th>VIN</th>
                <th className="text-right">Price</th>
                <th className="text-right">Miles</th>
                <th>Status</th>
                <th>Website</th>
                <th className="text-right">Days</th>
                <th>Guide</th>
              </tr>
            </thead>
            <tbody>
              {items.map((v) => (
                <tr key={v.id} className="cursor-pointer" onClick={() => nav(`/vehicles/${v.id}`)}>
                  <td onClick={(e) => e.stopPropagation()}>
                    <input type="checkbox" aria-label={`Select ${v.title}`} checked={picked.has(v.id)} onChange={() => toggle(v.id)} />
                  </td>
                  <td>
                    <div className="flex items-center gap-2.5">
                      <Thumb v={v} className="h-10 w-14 shrink-0" />
                      <div>
                        <Link to={`/vehicles/${v.id}`} className="font-medium hover:underline" onClick={(e) => e.stopPropagation()}>
                          {v.title || "Untitled vehicle"}
                        </Link>
                        <div className="text-[12px] text-text-3">
                          {[v.exterior_color, v.body_style].filter(Boolean).join(" · ")}
                          {v.photo_count > 0 && ` · ${v.photo_count} photo${v.photo_count === 1 ? "" : "s"}`}
                        </div>
                      </div>
                    </div>
                  </td>
                  <td className="tabular">{v.stock_number}</td>
                  <td className="tabular font-mono text-[12px]">{v.vin || "—"}</td>
                  <td className="tabular text-right">{money(v.status === "sold" && v.sold_price ? v.sold_price : v.asking_price)}</td>
                  <td className="tabular text-right">{miles(v.mileage)}</td>
                  <td>
                    <StatusBadge status={v.status} />
                  </td>
                  <td>
                    <WebBadge state={v.web_state} />
                  </td>
                  <td className="tabular text-right">{v.days_in_inventory}</td>
                  <td>{v.buyers_guide === "missing" ? <Badge tone="amber">Missing</Badge> : <Badge tone="green">{v.buyers_guide === "signed" ? "Signed" : "Ready"}</Badge>}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3 2xl:grid-cols-4">
          {items.map((v) => (
            <div key={v.id} className="relative overflow-hidden rounded-xl border border-border bg-panel">
              <input type="checkbox" aria-label={`Select ${v.title}`} className="absolute top-2 left-2 z-10 size-5" checked={picked.has(v.id)} onChange={() => toggle(v.id)} />
              <Link to={`/vehicles/${v.id}`} className="block">
                <Thumb v={v} className="aspect-[4/3] w-full rounded-none" />
                <div className="p-3">
                  <div className="font-semibold">{v.title || "Untitled vehicle"}</div>
                  <div className="text-[13px] text-text-2">
                    #{v.stock_number} · {miles(v.mileage)}
                  </div>
                  <div className="mt-1 text-[18px] font-semibold">{money(v.asking_price)}</div>
                  <div className="mt-2 flex flex-wrap gap-1">
                    <StatusBadge status={v.status} />
                    <WebBadge state={v.web_state} />
                    {v.buyers_guide === "missing" && <Badge tone="amber">No guide</Badge>}
                  </div>
                </div>
              </Link>
            </div>
          ))}
        </div>
      )}
      {pages > 1 && (
        <div className="no-print mt-3 flex items-center justify-center gap-2">
          <Button size="sm" disabled={Number(filter.page) <= 1} onClick={() => set("page", String(Number(filter.page) - 1))}>
            Previous
          </Button>
          <span className="text-text-2">
            Page {filter.page} of {pages}
          </span>
          <Button size="sm" disabled={Number(filter.page) >= pages} onClick={() => set("page", String(Number(filter.page) + 1))}>
            Next
          </Button>
        </div>
      )}
    </div>
  );
}
