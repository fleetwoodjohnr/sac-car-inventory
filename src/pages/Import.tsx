import { useEffect, useState } from "react";
import { Link } from "react-router";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Download, FolderOpen, Globe, RotateCw, Upload, X } from "lucide-react";
import { api, can, put, type Photo, type Session } from "../api";
import { toUploadable } from "../Photos";
import { unzip } from "../zip";
import { Badge, Button, Card, Check, Notice, PageHeader, Select, TextInput, cx, errText, useToast } from "../ui";

export type ImportRow = { line: number; action: string; message: string; stock_number: string; vin: string; title: string; photos: string[]; photo_files: string[] };
/** A dropped or chosen file, with its path inside the dropped folder or zip. */
export type Dropped = { file: File; path: string };

const SHEET = /\.(csv|xlsx|xls|ods|html?)$/i;
const IMAGE = /\.(jpe?g|png|webp|hei[cf])$/i;
const isHeic = (p: Dropped) => /\.hei[cf]$/i.test(p.path);
const natural = (a: string, b: string) => a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" });

/**
 * Which photos belong to which row: a folder named after the VIN or stock number, a file named
 * after it ("SA1001.jpg", "SA1001-2.jpg", "1HGCM82633A004352 front.jpg"), or a file named in the
 * row's photo columns. "IMG_1001.jpg" doesn't attach itself to stock number 1001. Each photo
 * goes to one row; names listed in the row come first, in their order, then by file name.
 */
export function matchPhotos(rows: ImportRow[], photos: Dropped[]): { byLine: Map<number, Dropped[]>; unmatched: Dropped[] } {
  const byLine = new Map<number, Dropped[]>();
  const used = new Set<Dropped>();
  for (const r of rows) {
    if (r.action !== "create" && r.action !== "update") continue;
    const keys = [r.vin, r.stock_number].filter(Boolean).map((k) => k.toLowerCase());
    const listed = r.photo_files.map((n) => n.toLowerCase());
    const rank = (p: Dropped) => listed.indexOf(p.path.split("/").pop()!.toLowerCase());
    const mine = photos.filter((p) => {
      if (used.has(p)) return false;
      const parts = p.path.toLowerCase().split("/");
      const file = parts.pop()!;
      const stem = file.replace(/\.[^.]+$/, "");
      return listed.includes(file) || keys.some((k) => parts.includes(k) || stem === k || (stem.startsWith(k) && "-_ .(".includes(stem[k.length])));
    });
    mine.sort((a, b) => {
      const [x, y] = [rank(a), rank(b)];
      if (x >= 0 || y >= 0) return (x < 0 ? Infinity : x) - (y < 0 ? Infinity : y);
      const stem = (p: Dropped) => p.path.replace(/\.[^./]+$/, "");
      return natural(stem(a), stem(b));
    });
    mine.forEach((p) => used.add(p));
    if (mine.length) byLine.set(r.line, mine);
  }
  return { byLine, unmatched: photos.filter((p) => !used.has(p)) };
}

/** Everything inside dropped folders (DataTransferItem entries must be read during the drop). */
function fromDrop(dt: DataTransfer): Promise<Dropped[]> {
  const entries = [...dt.items].map((i) => i.webkitGetAsEntry?.()).filter((e): e is FileSystemEntry => !!e);
  if (!entries.length) return Promise.resolve([...dt.files].map((f) => ({ file: f, path: f.name })));
  const out: Dropped[] = [];
  const walk = async (e: FileSystemEntry): Promise<void> => {
    if (e.isFile) {
      const file = await new Promise<File>((res, rej) => (e as FileSystemFileEntry).file(res, rej));
      out.push({ file, path: e.fullPath.replace(/^\//, "") });
      return;
    }
    const reader = (e as FileSystemDirectoryEntry).createReader();
    for (;;) {
      const batch = await new Promise<FileSystemEntry[]>((res, rej) => reader.readEntries(res, rej));
      if (!batch.length) return;
      for (const c of batch) await walk(c);
    }
  };
  return entries.reduce((p, e) => p.then(() => walk(e)), Promise.resolve()).then(() => out);
}

function Thumb({ p, rotation, onRotate }: { p: Dropped; rotation: number; onRotate: () => void }) {
  const [url, setUrl] = useState("");
  useEffect(() => {
    if (isHeic(p)) return;
    const u = URL.createObjectURL(p.file);
    setUrl(u);
    return () => URL.revokeObjectURL(u);
  }, [p]);
  const name = p.path.split("/").pop();
  return (
    <div className="relative size-16 shrink-0 overflow-hidden rounded border border-border bg-panel-2" title={name}>
      {url ? (
        <img src={url} alt={name} loading="lazy" className="size-full object-cover transition-transform" style={{ transform: `rotate(${rotation}deg)` }} />
      ) : (
        <span className="block p-1 text-[10px] break-all text-text-3">{name}</span>
      )}
      <button type="button" aria-label={`Rotate ${name}`} title="Rotate" onClick={onRotate} className="absolute right-0.5 bottom-0.5 rounded bg-black/60 p-0.5 text-white hover:bg-black/80">
        <RotateCw className="size-3.5" />
      </button>
    </div>
  );
}

type Preview = { headers: string[]; mapping: string[]; fields: string[]; rows: ImportRow[] };

export default function ImportPage({ session }: { session: Session }) {
  const toast = useToast();
  const qc = useQueryClient();
  const [sheet, setSheet] = useState<File | null>(null);
  const [photos, setPhotos] = useState<Dropped[]>([]);
  const [turns, setTurns] = useState<Record<string, number>>({});
  const [url, setUrl] = useState("");
  const [over, setOver] = useState(false);
  const [opts, setOpts] = useState({ mapping: [] as string[], duplicates: "skip", import_costs: false, decode: true });
  const [prev, setPrev] = useState<Preview | null>(null);
  const [busy, setBusy] = useState("");
  const [progress, setProgress] = useState<string | null>(null);

  const send = async (path: string, o = opts, file = sheet) => {
    const fd = new FormData();
    fd.append("options", JSON.stringify(o));
    fd.append("file", file!, file!.name);
    return api(path, { form: fd });
  };
  const preview = async (o = opts, file = sheet) => {
    if (!file) return;
    setBusy("preview");
    try {
      const p = (await send("/api/import/preview", o, file)) as Preview;
      setPrev(p);
      setOpts({ ...o, mapping: p.mapping });
    } catch (e) {
      setPrev(null);
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };
  const takeSheet = (f: File) => {
    setSheet(f);
    const o = { ...opts, mapping: [] };
    setOpts(o);
    void preview(o, f);
  };

  const add = async (list: Dropped[]) => {
    try {
      const all: Dropped[] = [];
      for (const d of list) {
        if (/\.zip$/i.test(d.path)) all.push(...(await unzip(d.file)).map((z) => ({ ...z, path: `${d.path.replace(/\.zip$/i, "")}/${z.path}` })));
        else all.push(d);
      }
      const sheets = all.filter((d) => SHEET.test(d.path));
      const pics = all.filter((d) => IMAGE.test(d.path) || d.file.type.startsWith("image/"));
      if (pics.length) setPhotos((old) => [...old, ...pics.filter((p) => !old.some((o) => o.path === p.path && o.file.size === p.file.size))]);
      if (sheets.length > 1) toast(`Using ${sheets[0].path}; drop one spreadsheet at a time.`, "danger");
      if (sheets.length) takeSheet(sheets[0].file);
      if (!sheets.length && !pics.length) toast("Drop a CSV or Excel file, a saved web page, a zip, or photos.", "danger");
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  const readPage = async () => {
    setBusy("page");
    try {
      const csv = await api<string>("/api/import/page", { body: { url: url.trim() } });
      takeSheet(new File([csv], "page.csv", { type: "text/csv" }));
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };
  const clear = () => {
    setSheet(null);
    setPhotos([]);
    setTurns({});
    setPrev(null);
  };

  const matched = prev ? matchPhotos(prev.rows, photos) : { byLine: new Map<number, Dropped[]>(), unmatched: photos };
  const counts = prev?.rows.reduce<Record<string, number>>((a, r) => ((a[r.action] = (a[r.action] ?? 0) + 1), a), {});
  const total = [...matched.byLine.values()].reduce((n, l) => n + l.length, 0);

  const commit = async () => {
    setBusy("commit");
    try {
      const r = (await send("/api/import/commit")) as { created: number; updated: number; skipped: number; vehicles: { line: number; id: string }[] };
      const errors: string[] = [];
      let n = 0;
      for (const { line, id } of r.vehicles) {
        for (const p of matched.byLine.get(line) ?? []) {
          setProgress(`Uploading photo ${++n} of ${total}…`);
          const name = p.path.split("/").pop()!;
          try {
            const fd = new FormData();
            fd.append("file", await toUploadable(p.file), name.replace(/\.hei[cf]$/i, ".jpg"));
            const up = await api<{ added: Photo[]; errors: string[] }>(`/api/vehicles/${id}/photos`, { form: fd });
            errors.push(...up.errors);
            const deg = turns[p.path] ?? 0;
            if (deg && up.added[0]) await put(`/api/photos/${up.added[0].id}`, { rotation: deg, crop: null });
          } catch (e) {
            errors.push(`${name}: ${errText(e)}`);
          }
        }
      }
      setProgress(null);
      toast(
        `Imported: ${r.created} new, ${r.updated} updated, ${r.skipped} skipped${total ? `, ${total - errors.length} photo(s) added` : ""}.` +
          (errors.length ? ` Problems: ${errors.join(" ")}` : ""),
        errors.length ? "danger" : undefined,
      );
      clear();
      qc.invalidateQueries({ queryKey: ["vehicles"] });
    } catch (e) {
      setProgress(null);
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };

  const setOpt = (o: typeof opts) => (setOpts(o), void preview(o));

  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-4">
      <PageHeader
        title="Import vehicles"
        actions={
          <Link to="/inventory">
            <Button>
              <ArrowLeft className="size-4" /> Inventory
            </Button>
          </Link>
        }
      />
      <Card>
        <div
          onDragOver={(e) => (e.preventDefault(), setOver(true))}
          onDragLeave={() => setOver(false)}
          onDrop={(e) => {
            e.preventDefault();
            setOver(false);
            void fromDrop(e.dataTransfer).then(add);
          }}
          className={cx("flex flex-col items-center gap-3 rounded-lg border-2 border-dashed p-6 text-center", over ? "border-accent bg-hover" : "border-border-strong")}
        >
          <Upload className="size-8 text-text-3" />
          <p className="max-w-xl text-text-2">
            Drop a <strong>CSV or Excel</strong> file here, or a <strong>folder or zip</strong> holding the spreadsheet and the photos. Name each photo, or its folder, after the vehicle's VIN or
            stock number (for example <code>SA1001-1.jpg</code>), or list the file names in the spreadsheet's photo columns.
          </p>
          <div className="flex flex-wrap justify-center gap-2">
            <label className="inline-flex h-10 cursor-pointer items-center gap-1.5 rounded-lg border border-border-strong bg-panel px-3.5 font-medium hover:bg-hover">
              <Upload className="size-4" /> Choose files
              <input type="file" multiple accept=".csv,.xlsx,.xls,.ods,.html,.htm,.zip,image/*,.heic,.heif" className="sr-only" onChange={(e) => (void add([...(e.target.files ?? [])].map((f) => ({ file: f, path: f.name }))), (e.target.value = ""))} />
            </label>
            <label className="inline-flex h-10 cursor-pointer items-center gap-1.5 rounded-lg border border-border-strong bg-panel px-3.5 font-medium hover:bg-hover">
              <FolderOpen className="size-4" /> Choose a folder
              <input type="file" multiple className="sr-only" {...({ webkitdirectory: "" } as object)} onChange={(e) => (void add([...(e.target.files ?? [])].map((f) => ({ file: f, path: f.webkitRelativePath || f.name }))), (e.target.value = ""))} />
            </label>
            <a href="/api/templates/sheet.csv" className="inline-flex h-10 items-center gap-1.5 rounded-lg px-3.5 font-medium text-accent-ink hover:bg-hover">
              <Download className="size-4" /> Spreadsheet template
            </a>
          </div>
        </div>
        <div className="mt-4 flex flex-wrap items-end gap-2">
          <TextInput
            className="min-w-72 flex-1"
            label="Or read a web page"
            placeholder="https://…"
            value={url}
            onChange={setUrl}
            hint="A dealer, marketplace or auction listing page. If its cars load as you scroll, save the page in your browser (Ctrl+S) and drop the .html file above instead. Your own website's cars come from its sheet: import a CSV download of the sheet."
          />
          <Button disabled={!/^https:\/\/./i.test(url.trim())} busy={busy === "page"} onClick={readPage}>
            <Globe className="size-4" /> Read page
          </Button>
        </div>
        {(sheet || photos.length > 0) && (
          <div className="mt-3 flex flex-wrap items-center gap-2 text-text-2">
            {sheet && <Badge tone="blue">{sheet.name}</Badge>}
            {photos.length > 0 && <Badge>{photos.length} photo{photos.length === 1 ? "" : "s"}</Badge>}
            <Button size="sm" variant="ghost" onClick={clear}>
              <X className="size-4" /> Clear
            </Button>
          </div>
        )}
      </Card>

      {!sheet && photos.length > 0 && <Notice>Add the spreadsheet to match these photos to vehicles.</Notice>}
      {prev && (
        <Card title="Check before importing">
          <div className="flex flex-col gap-3">
            <div className="flex flex-wrap items-end gap-3">
              <Select label="Already in inventory" value={opts.duplicates} onChange={(v) => setOpt({ ...opts, duplicates: v })} options={[["skip", "Skip it"], ["update", "Update it"]]} />
              <Check label="Fill in missing details from the VIN" checked={opts.decode} onChange={(v) => setOpt({ ...opts, decode: v })} />
              {can(session, "vehicles.costs") && <Check label="Import cost columns" checked={opts.import_costs} onChange={(v) => setOpt({ ...opts, import_costs: v })} />}
            </div>
            <details>
              <summary className="cursor-pointer font-medium">Columns</summary>
              <div className="mt-2 grid gap-2 sm:grid-cols-3">
                {prev.headers.map((h, i) => (
                  <label key={i} className="flex items-center gap-2 text-[13px]">
                    <span className="w-32 shrink-0 truncate" title={h}>{h}</span>
                    <select className="field" value={opts.mapping[i] ?? ""} onChange={(e) => setOpts({ ...opts, mapping: opts.mapping.map((m, j) => (j === i ? e.target.value : m)) })}>
                      <option value="">(ignore)</option>
                      {prev.fields.map((f) => <option key={f} value={f}>{f}</option>)}
                    </select>
                  </label>
                ))}
              </div>
              <Button className="mt-2" size="sm" busy={busy === "preview"} onClick={() => preview(opts)}>Update preview</Button>
            </details>
            <p>
              {counts?.create ?? 0} new · {counts?.update ?? 0} update · {counts?.skip ?? 0} skip · <span className={counts?.error ? "text-danger" : ""}>{counts?.error ?? 0} with problems</span>
              {total > 0 && ` · ${total} photo${total === 1 ? "" : "s"} to upload`}
            </p>
            <div className="max-h-[60vh] overflow-auto rounded-lg border border-border">
              <table className="data">
                <thead><tr><th>Line</th><th>Action</th><th>Stock</th><th>VIN</th><th>Vehicle</th><th>Photos</th><th>Note</th></tr></thead>
                <tbody>
                  {prev.rows.map((r) => {
                    const mine = matched.byLine.get(r.line) ?? [];
                    return (
                      <tr key={r.line}>
                        <td>{r.line}</td>
                        <td><Badge tone={r.action === "error" ? "red" : r.action === "create" ? "green" : r.action === "update" ? "blue" : "gray"}>{r.action}</Badge></td>
                        <td>{r.stock_number}</td>
                        <td className="font-mono text-[12px]">{r.vin}</td>
                        <td>{r.title}</td>
                        <td>
                          <div className="flex max-w-md gap-1 overflow-x-auto">
                            {mine.map((p) => <Thumb key={p.path} p={p} rotation={turns[p.path] ?? 0} onRotate={() => setTurns((t) => ({ ...t, [p.path]: ((t[p.path] ?? 0) + 90) % 360 }))} />)}
                          </div>
                          {r.photos.length > 0 && <span className="text-[12px] text-text-3">{r.photos.length} from web addresses</span>}
                        </td>
                        <td className="text-[13px] text-text-2">{r.message}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
            {matched.unmatched.length > 0 && (
              <Notice tone="warn">
                {matched.unmatched.length} photo{matched.unmatched.length === 1 ? " doesn't" : "s don't"} belong to a vehicle being imported and won't be uploaded:{" "}
                {matched.unmatched.slice(0, 8).map((p) => p.path).join(", ")}
                {matched.unmatched.length > 8 && ", …"}. Name them, or their folder, after the VIN or stock number.
              </Notice>
            )}
            <div className="flex flex-wrap items-center gap-3">
              <Button variant="primary" busy={busy === "commit"} disabled={!counts?.create && !counts?.update} onClick={commit}>Import</Button>
              {progress && <span className="text-text-2">{progress}</span>}
            </div>
            <p className="text-[12px] text-text-3">
              Imported vehicles start unpublished, so nothing reaches the website until someone publishes it. Photos from web addresses and details from VINs are filled in during the next minute.
            </p>
          </div>
        </Card>
      )}
    </div>
  );
}
