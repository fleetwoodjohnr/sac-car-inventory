import { useEffect, useState, type ReactNode } from "react";
import { NavLink, Navigate, Route, Routes } from "react-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Copy, Download, ExternalLink, FileSpreadsheet, KeyRound, LogOut, RefreshCw, ShieldCheck, Upload } from "lucide-react";
import { api, isLocal, can, del, get, post, put, type SessionRow, type Session, type User } from "../api";
import { Badge, Button, Card, Check, ErrorBox, Modal, Notice, PageHeader, Select, Spinner, TextArea, TextInput, cx, errText, useToast, when } from "../ui";

// ---------------------------------------------------------------- shared settings state

type Dealership = Record<"name" | "street" | "city" | "state" | "zip" | "phone" | "email" | "website" | "license_number" | "contact_person" | "complaints_contact" | "complaints_phone" | "complaints_email" | "logo" | "stock_prefix" | "default_warranty" | "default_language", string>;
type Server = { lan_enabled: boolean; hostname: string; port: number; https: boolean; https_port: number; bind_address: string; mdns: boolean; extra_hosts: string[]; allowed_networks: string[] };
type AppS = {
  theme: string;
  inventory_view: string;
  date_format: string;
  notifications: boolean;
  launch_at_login: boolean;
  start_minimized: boolean;
  close_to_tray: boolean;
  confirm_quit: boolean;
  auto_server: boolean;
  auto_sync: boolean;
  sync_interval_minutes: number;
  sync_max_attempts: number;
  backup_auto: boolean;
  backup_interval_hours: number;
  backup_keep: number;
  backup_to_drive: boolean;
  update_repo: string;
  update_channel: string;
  update_auto_check: boolean;
  setup_complete: boolean;
  server: Server;
};
type Website = { site_url: string; inventory_url: string; detail_url_pattern: string; min_photos: number; require_price: boolean; available_status: string; image_provider: string };
type All = { dealership: Dealership; app: AppS; website: Website; autostart: boolean | null; bundle: string | null; data_dir: string | null; secret_store: string };

const useAll = () => useQuery({ queryKey: ["settings"], queryFn: () => get<All>("/api/settings") });

/** Load one section into a local draft and save it back. */
function useDraft<T>(pick: (a: All) => T, path: string) {
  const qc = useQueryClient();
  const toast = useToast();
  const all = useAll();
  const [draft, setDraft] = useState<T | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (all.data && draft === null) setDraft(structuredClone(pick(all.data)));
  }, [all.data]); // eslint-disable-line react-hooks/exhaustive-deps
  const save = async (extra: Record<string, unknown> = {}) => {
    setBusy(true);
    try {
      await put(path, { ...draft, ...extra });
      await qc.invalidateQueries({ queryKey: ["settings"] });
      qc.invalidateQueries({ queryKey: ["network"] });
      qc.invalidateQueries({ queryKey: ["setup"] }); // carries the theme
      setDraft(null);
      toast("Saved");
      return true;
    } catch (e) {
      toast(errText(e), "danger");
      return false;
    } finally {
      setBusy(false);
    }
  };
  return { all, draft, setDraft, save, busy };
}

const num = (v: string) => Number(v.replace(/\D/g, "") || 0);

// ---------------------------------------------------------------- dealership

export function DealershipSection({ onSaved }: { onSaved?: () => void }) {
  const { draft: d, setDraft, save, busy } = useDraft((a) => a.dealership, "/api/settings/dealership");
  if (!d) return <Spinner />;
  const f = (k: keyof Dealership, label: string, extra: object = {}) => <TextInput key={k} label={label} value={d[k]} onChange={(v) => setDraft({ ...d, [k]: v })} {...extra} />;
  const logo = (file: File | undefined) => {
    if (!file) return;
    if (file.size > 512 * 1024) return alert("Choose a logo under 512 KB.");
    const r = new FileReader();
    r.onload = () => setDraft({ ...d, logo: String(r.result) });
    r.readAsDataURL(file);
  };
  return (
    <div className="flex flex-col gap-4">
      <div className="grid gap-3 sm:grid-cols-2">
        {f("name", "Dealership name", { required: true })}
        {f("license_number", "Dealer license number")}
        {f("street", "Street address")}
        {f("city", "City")}
        {f("state", "State")}
        {f("zip", "ZIP")}
        {f("phone", "Phone", { type: "tel" })}
        {f("email", "Email", { type: "email" })}
        {f("website", "Website")}
        {f("contact_person", "Contact person")}
      </div>
      <fieldset className="grid gap-3 sm:grid-cols-3">
        <legend className="mb-2 font-semibold">Complaints contact (printed on the back of the Buyer's Guide)</legend>
        {f("complaints_contact", "Name or title")}
        {f("complaints_phone", "Phone", { type: "tel" })}
        {f("complaints_email", "Email", { type: "email" })}
      </fieldset>
      <div className="grid gap-3 sm:grid-cols-3">
        {f("stock_prefix", "Stock number prefix", { hint: "New vehicles get the next number, e.g. SA-0042." })}
        <Select label="Buyer's Guide default language" value={d.default_language || "en"} onChange={(v) => setDraft({ ...d, default_language: v })} options={[["en", "English"], ["es", "Spanish"]]} />
        <div className="flex flex-col gap-1">
          <span className="text-[13px] font-medium text-text-2">Logo</span>
          <div className="flex items-center gap-2">
            {d.logo && <img src={d.logo} alt="Logo" className="h-10 max-w-32 object-contain" />}
            <label className="inline-flex h-10 cursor-pointer items-center rounded-lg border border-border-strong px-3 hover:bg-hover">
              Choose…
              <input type="file" accept="image/png,image/jpeg,image/svg+xml" className="sr-only" onChange={(e) => logo(e.target.files?.[0])} />
            </label>
            {d.logo && <Button variant="ghost" size="sm" onClick={() => setDraft({ ...d, logo: "" })}>Remove</Button>}
          </div>
        </div>
      </div>
      <div>
        <Button variant="primary" busy={busy} onClick={async () => (await save()) && onSaved?.()}>Save dealership</Button>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- application

function AppSection() {
  const { all, draft: a, setDraft, save, busy } = useDraft((x) => x.app, "/api/settings/app");
  if (!a) return <Spinner />;
  const set = (p: Partial<AppS>) => setDraft({ ...a, ...p });
  const desktop = all.data?.bundle !== null && all.data?.autostart !== null;
  return (
    <div className="flex flex-col gap-5">
      <section>
        <h3 className="mb-2 font-semibold">Look</h3>
        <div className="grid gap-3 sm:grid-cols-3">
          <Select label="Theme" value={a.theme} onChange={(v) => set({ theme: v })} options={[["system", "Match the computer"], ["light", "Light"], ["dark", "Dark"]]} />
        </div>
      </section>
      {desktop && (
        <section>
          <h3 className="mb-1 font-semibold">This computer</h3>
          <Check label="Start when I sign in to the computer" checked={a.launch_at_login} onChange={(v) => set({ launch_at_login: v })} />
          <Check label="Start minimized to the tray" checked={a.start_minimized} onChange={(v) => set({ start_minimized: v })} />
          <Check label="Closing the window keeps the app running in the tray" hint="Phones and sync keep working while the window is closed." checked={a.close_to_tray} onChange={(v) => set({ close_to_tray: v })} />
          <Check label="Ask before quitting while work is waiting" checked={a.confirm_quit} onChange={(v) => set({ confirm_quit: v })} />
        </section>
      )}
      <section>
        <h3 className="mb-1 font-semibold">Sync</h3>
        <Check label="Send changes to Google automatically" checked={a.auto_sync} onChange={(v) => set({ auto_sync: v })} />
        <div className="mt-2 grid gap-3 sm:grid-cols-3">
          <TextInput label="Give up after this many tries" inputMode="numeric" value={String(a.sync_max_attempts)} onChange={(v) => set({ sync_max_attempts: num(v) })} hint="Changes are sent right away; failures are retried with growing waits." />
        </div>
      </section>
      <section>
        <h3 className="mb-1 font-semibold">Backups</h3>
        <Check label="Back up automatically" checked={a.backup_auto} onChange={(v) => set({ backup_auto: v })} />
        <Check label="Also copy each backup to Google Drive" checked={a.backup_to_drive} onChange={(v) => set({ backup_to_drive: v })} />
        <div className="mt-2 grid gap-3 sm:grid-cols-3">
          <TextInput label="Every (hours)" inputMode="numeric" value={String(a.backup_interval_hours)} onChange={(v) => set({ backup_interval_hours: num(v) })} />
          <TextInput label="Keep this many" inputMode="numeric" value={String(a.backup_keep)} onChange={(v) => set({ backup_keep: num(v) })} />
        </div>
      </section>
      <section>
        <h3 className="mb-1 font-semibold">Updates</h3>
        <Check label="Check for updates automatically" checked={a.update_auto_check} onChange={(v) => set({ update_auto_check: v })} />
        <div className="mt-2 grid gap-3 sm:grid-cols-2">
          <TextInput label="GitHub repository" value={a.update_repo} onChange={(v) => set({ update_repo: v })} hint="owner/name. Only releases signed with this app's key are installed." />
        </div>
      </section>
      <div>
        <Button variant="primary" busy={busy} onClick={() => save(desktop ? { autostart: a.launch_at_login } : {})}>Save</Button>
      </div>
      {isLocal() && <StartOver />}
    </div>
  );
}

function StartOver() {
  const [open, setOpen] = useState(false);
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<unknown>(null);
  const erase = async () => {
    setBusy(true);
    setErr(null);
    try {
      await post("/api/erase", { confirm: typed });
      location.href = "/";
    } catch (e) {
      setErr(e);
      setBusy(false);
    }
  };
  return (
    <section className="border-t border-border pt-4">
      <h3 className="mb-1 font-semibold">Start over</h3>
      <p className="mb-2 text-text-2">Erase every vehicle, photo, document, user, setting and backup on this computer, forget the Google sign-in, and run setup again. The website sheet and Drive files stay in Google.</p>
      <Button variant="danger" onClick={() => setOpen(true)}>Erase everything…</Button>
      {open && (
        <Modal
          open
          title="Erase everything and start setup again?"
          onClose={() => setOpen(false)}
          footer={<><Button onClick={() => setOpen(false)}>Cancel</Button><Button variant="danger" busy={busy} disabled={typed !== "ERASE"} onClick={erase}>Erase everything</Button></>}
        >
          <div className="flex flex-col gap-3">
            <Notice tone="danger">This can't be undone. To keep a copy, first go to Backups → Back up now → Download.</Notice>
            <TextInput label="Type ERASE to confirm" value={typed} onChange={setTyped} autoCapitalize="characters" autoComplete="off" />
            <ErrorBox error={err} />
          </div>
        </Modal>
      )}
    </section>
  );
}

// ---------------------------------------------------------------- network

type Lan = { enabled: boolean; http_url: string | null; https_url: string | null; mdns_url: string | null; mdns_https_url: string | null; addresses: string[]; error: string | null; ca_fingerprint: string | null };
type Net = { status: Lan; interfaces: { name: string; ip: string }[]; qr_svg: string | null; os: string };

/** `http://name.local/` with the port only when it isn't the standard one (as the server writes them). */
const siteUrl = (scheme: "http" | "https", host: string, port: number) => `${scheme}://${host}${port === (scheme === "http" ? 80 : 443) ? "" : `:${port}`}/`;

function Address({ url, big }: { url: string; big?: boolean }) {
  return (
    <div className="flex min-w-0 items-center gap-2">
      <code className={cx("min-w-0 break-all rounded bg-panel-2 px-2 py-1", big && "text-[17px] font-semibold")}>{url}</code>
      <Button size="sm" variant="ghost" aria-label="Copy" onClick={() => navigator.clipboard?.writeText(url)}><Copy className="size-4" /></Button>
    </div>
  );
}

export function NetworkSection({ onSaved }: { onSaved?: () => void }) {
  const toast = useToast();
  const { draft: a, setDraft, save, busy } = useDraft((x) => x.app, "/api/settings/app");
  const net = useQuery({ queryKey: ["network"], queryFn: () => get<Net>("/api/network"), refetchInterval: 15_000 });
  const [allowing, setAllowing] = useState(false);
  if (!a || !net.data) return net.error ? <ErrorBox error={net.error} /> : <Spinner />;
  const s = a.server;
  const setS = (p: Partial<Server>) => setDraft({ ...a, server: { ...s, ...p } });
  const st = net.data.status;
  const name = st.mdns_url ?? st.http_url ?? st.https_url;
  const secure = st.mdns_https_url ?? st.https_url;
  const fallbacks = [st.http_url, st.https_url].filter((u): u is string => !!u && u !== name && u !== secure);
  const allow = async () => {
    setAllowing(true);
    try {
      await post("/api/network/firewall");
      toast("Phones can connect");
      net.refetch();
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setAllowing(false);
    }
  };
  return (
    <div className="flex flex-col gap-4">
      <Check
        label="Let phones and other computers on the dealership network use the app"
        hint="Off: only this computer can open it. Only devices on private networks are allowed, and everyone still signs in."
        checked={s.lan_enabled}
        onChange={(v) => setS({ lan_enabled: v })}
      />
      <Check label="Start the network server when the app starts" checked={a.auto_server} onChange={(v) => setDraft({ ...a, auto_server: v })} />
      {s.lan_enabled && (
        <>
          <div className="grid gap-3 sm:grid-cols-2">
            <TextInput label="Name on the network" value={s.hostname} onChange={(v) => setS({ hostname: v.toLowerCase().replace(/[^a-z0-9-]/g, "") })} hint={`Phones open ${siteUrl("http", `${s.hostname}.local`, s.port)}`} />
            <Select label="Network card" value={s.bind_address} onChange={(v) => setS({ bind_address: v })} options={[["", "All"], ...net.data.interfaces.map((i) => [i.ip, `${i.name} (${i.ip})`] as [string, string])]} />
          </div>
          <div>
            <Check label="Also serve https (needed for live camera scanning on phones)" checked={s.https} onChange={(v) => setS({ https: v })} />
            <Check label="Announce the name on the network (mDNS)" checked={s.mdns} onChange={(v) => setS({ mdns: v })} />
          </div>
          <details className="text-[13px]">
            <summary className="cursor-pointer font-medium text-text-2">Advanced: ports</summary>
            <div className="mt-2 grid max-w-md gap-3 sm:grid-cols-2">
              <TextInput label="Port" inputMode="numeric" value={String(s.port)} onChange={(v) => setS({ port: num(v) })} hint="80 = no number in the address." />
              <TextInput label="Secure (https) port" inputMode="numeric" value={String(s.https_port)} onChange={(v) => setS({ https_port: num(v) })} hint="Standard: 443." />
            </div>
          </details>
        </>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="primary" busy={busy} onClick={async () => (await save()) && (net.refetch(), onSaved?.())}>Save and apply</Button>
        {s.lan_enabled && net.data.os === "linux" && isLocal() && (
          <Button busy={allowing} onClick={allow}><ShieldCheck className="size-4" /> Allow phones to connect</Button>
        )}
      </div>
      {s.lan_enabled && net.data.os === "linux" && isLocal() && (
        <p className="-mt-2 text-[12px] text-text-3">Once per computer (the installed app does it for you): lets the app use the standard web ports and lets phones through the firewall. Asks for the administrator password.</p>
      )}
      {st.error && <Notice tone="danger">{st.error}</Notice>}
      {st.enabled && name && (
        <div className="grid gap-4 rounded-xl border border-border p-4 sm:grid-cols-[200px_minmax(0,1fr)]">
          {net.data.qr_svg && <div className="self-start rounded-lg bg-white p-2 [&>svg]:block [&>svg]:h-auto [&>svg]:w-full" aria-label="QR code for phones" dangerouslySetInnerHTML={{ __html: net.data.qr_svg }} />}
          <div className="flex min-w-0 flex-col gap-2">
            <p className="font-semibold">On a phone connected to the dealership Wi-Fi, scan the code or open:</p>
            <Address url={name} big />
            {secure && secure !== name && (
              <>
                <p className="text-[13px] text-text-2">Secure address, for scanning VINs with the live camera:</p>
                <Address url={secure} />
              </>
            )}
            {fallbacks.length > 0 && (
              <>
                <p className="text-[13px] text-text-2">If the name doesn't open on a phone, use this computer's address:</p>
                {fallbacks.map((u) => <Address key={u} url={u} />)}
              </>
            )}
            {st.https_url && (
              <details className="text-[13px]">
                <summary className="cursor-pointer font-medium">Phones show a certificate warning on the secure address</summary>
                <ol className="mt-2 ml-5 list-decimal space-y-1 text-text-2">
                  <li>On the phone, open <code className="break-all">{(st.http_url ?? name) + "ca.cer"}</code> to download this computer's certificate.</li>
                  <li><strong>iPhone:</strong> Settings → General → VPN &amp; Device Management → install the profile, then Settings → General → About → Certificate Trust Settings → turn it on.</li>
                  <li><strong>Android:</strong> Settings → Security → Encryption &amp; credentials → Install a certificate → CA certificate.</li>
                  <li>Check the fingerprint matches: <code className="break-all">{st.ca_fingerprint}</code></li>
                </ol>
              </details>
            )}
            <div className="flex flex-wrap gap-2">
              <a href="/ca.cer" className="inline-flex h-8 items-center gap-1 rounded-lg border border-border-strong px-2.5 text-[13px] hover:bg-hover"><Download className="size-3.5" /> Certificate</a>
            </div>
            {net.data.os === "windows" && <p className="text-[12px] text-text-3">The first time, Windows asks whether to allow the app on networks. Choose <strong>Private networks</strong>.</p>}
          </div>
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- website

export function WebsiteSection({ onSaved }: { onSaved?: () => void }) {
  const { draft: w, setDraft, save, busy } = useDraft((x) => x.website, "/api/settings/website");
  if (!w) return <Spinner />;
  const set = (p: Partial<Website>) => setDraft({ ...w, ...p });
  return (
    <div className="flex flex-col gap-3">
      <div className="grid gap-3 sm:grid-cols-2">
        <TextInput label="Website address" value={w.site_url} onChange={(v) => set({ site_url: v })} placeholder="https://www.surrattauto.com" />
        <TextInput label="Inventory page" value={w.inventory_url} onChange={(v) => set({ inventory_url: v })} hint="Linked from each vehicle so staff can check the listing." />
        <TextInput label="Vehicle page pattern (optional)" value={w.detail_url_pattern} onChange={(v) => set({ detail_url_pattern: v })} placeholder="https://…/inventory/{slug}" hint="If the site has a page per vehicle, the app checks it for the VIN to confirm a listing is live." />
        <TextInput label="Status text for listed vehicles" value={w.available_status} onChange={(v) => set({ available_status: v })} hint="The website widget shows rows whose Status is “available”." />
        <TextInput label="Photos needed before listing" inputMode="numeric" value={String(w.min_photos)} onChange={(v) => set({ min_photos: num(v) })} />
      </div>
      <Check label="Require a price before listing" checked={w.require_price} onChange={(v) => set({ require_price: v })} />
      <div>
        <Button variant="primary" busy={busy} onClick={async () => (await save()) && onSaved?.()}>Save</Button>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------- Google

const Ext = ({ href, children }: { href: string; children: ReactNode }) => (
  <a className="font-medium text-accent-ink underline" target="_blank" rel="noreferrer" href={href}>
    {children} <ExternalLink className="inline size-3" />
  </a>
);

type GoogleS = {
  connected: boolean;
  client: { client_id: string; source: string } | null;
  settings: { account_email: string; connected_at: string; root_folder_id: string; root_folder_name: string; spreadsheet_id: string; spreadsheet_name: string; sheet_title: string; last_sync_at: string; last_error: string };
  scopes: string[];
};
type Preview = { headers: string[]; mapping: [string, string][]; missing_columns: string[]; unmapped_columns: string[]; sample_rows: string[][]; row_count: number; changes: [string, string, string, string][] };

export function GoogleSection() {
  const qc = useQueryClient();
  const toast = useToast();
  const g = useQuery({ queryKey: ["google"], queryFn: () => get<GoogleS>("/api/google") });
  const [json, setJson] = useState("");
  const [busy, setBusy] = useState("");
  const [result, setResult] = useState<Record<string, { ok: boolean; message: string }>>({});
  const [mapping, setMapping] = useState(false);
  const [preview, setPreview] = useState<Preview | null>(null);
  const run = async (key: string, fn: () => Promise<unknown>, msg?: string) => {
    setBusy(key);
    try {
      await fn();
      if (msg) toast(msg);
      await qc.invalidateQueries({ queryKey: ["google"] });
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };
  if (g.isLoading) return <Spinner />;
  if (g.error) return <ErrorBox error={g.error} retry={g.refetch} />;
  const d = g.data!;
  const s = d.settings;
  const local = isLocal();
  const step = (n: number, title: string, done: boolean, body: ReactNode) => (
    <li className="rounded-xl border border-border p-4">
      <h3 className="mb-2 flex items-center gap-2 font-semibold">
        <span className={cx("flex size-6 items-center justify-center rounded-full text-[13px]", done ? "bg-success text-white" : "bg-hover")}>{done ? "✓" : n}</span>
        {title}
      </h3>
      {body}
    </li>
  );
  const test = (what: string) =>
    run(`test-${what}`, async () => {
      const r = await post<{ ok: boolean; message: string }>("/api/google/test", { what });
      setResult((x) => ({ ...x, [what]: r }));
    });
  return (
    <ol className="flex flex-col gap-3">
      {step(
        1,
        "Google Cloud sign-in app",
        !!d.client,
        d.client ? (
          <div className="flex flex-wrap items-center gap-2">
            <span>Client <code className="text-[12px]">{d.client.client_id.slice(0, 24)}…</code> ({d.client.source === "built_in" ? "built in" : "imported"})</span>
            {local && d.client.source !== "built_in" && <Button size="sm" variant="ghost" onClick={() => run("forget", () => del("/api/google/client"), "Removed")}>Remove</Button>}
          </div>
        ) : !local ? (
          <Notice>Do this step on the dealership computer.</Notice>
        ) : (
          <div className="flex flex-col gap-3">
            <p className="text-text-2">Once, on this computer, about five minutes. Sign in to Google Cloud with the dealership's Google account; each link opens the right page.</p>
            <ol className="ml-5 list-decimal space-y-2 text-[13px]">
              <li><Ext href="https://console.cloud.google.com/projectcreate">Create a project</Ext>: name it “Surratt Inventory” and press <strong>Create</strong>.</li>
              <li><Ext href="https://console.cloud.google.com/flows/enableapi?apiid=drive.googleapis.com,sheets.googleapis.com">Turn on Google Drive and Google Sheets</Ext>: pick the project, then <strong>Next</strong> → <strong>Enable</strong>.</li>
              <li><Ext href="https://console.cloud.google.com/auth/overview">Set up sign-in</Ext>: <strong>Get started</strong>, app name “Surratt Inventory”, your email, Audience <strong>External</strong> (<strong>Internal</strong> if the dealership uses Google Workspace), contact email, agree, <strong>Create</strong>. Don't add a logo.</li>
              <li>
                <Ext href="https://console.cloud.google.com/auth/audience">Audience</Ext> → <strong>Publish app</strong> → <strong>Confirm</strong>. Without this Google blocks sign-in with “has not completed the Google verification process”. The app only asks for files it makes itself, so Google doesn't need to review it.
              </li>
              <li><Ext href="https://console.cloud.google.com/auth/clients/create">Create a client</Ext>: Application type <strong>Desktop app</strong> → <strong>Create</strong> → <strong>Download JSON</strong>.</li>
              <li>Choose that downloaded file here:</li>
            </ol>
            <div>
              <label className={cx("inline-flex h-10 cursor-pointer items-center gap-1.5 rounded-lg bg-accent px-3.5 font-medium text-accent-fg hover:brightness-110", busy === "client" && "pointer-events-none opacity-50")}>
                <Upload className="size-4" /> Choose the downloaded file
                <input
                  type="file"
                  accept=".json,application/json"
                  className="sr-only"
                  onChange={(e) => {
                    const f = e.target.files?.[0];
                    e.target.value = "";
                    if (f) run("client", async () => post("/api/google/client", { json: await f.text() }), "Google client saved. Now sign in.");
                  }}
                />
              </label>
            </div>
            <details className="text-[13px]">
              <summary className="cursor-pointer text-text-2">Or paste the file's contents</summary>
              <div className="mt-2 flex flex-col gap-2">
                <TextArea label="Client JSON" value={json} onChange={setJson} rows={4} />
                <div>
                  <Button variant="primary" busy={busy === "client"} disabled={!json.trim()} onClick={() => run("client", () => post("/api/google/client", { json }), "Saved")}>Save client</Button>
                </div>
              </div>
            </details>
          </div>
        ),
      )}
      {step(
        2,
        "Sign in with the dealership's Google account",
        d.connected,
        d.connected ? (
          <div className="flex flex-wrap items-center gap-2">
            <span>Connected as <strong>{s.account_email}</strong> since {when(s.connected_at)}.</span>
            <Button size="sm" variant="ghost" onClick={() => confirm("Disconnect Google? Sync stops until you sign in again.") && run("disc", () => post("/api/google/disconnect"), "Disconnected")}>
              <LogOut className="size-3.5" /> Disconnect
            </Button>
          </div>
        ) : !local ? (
          <Notice>Sign in on the dealership computer.</Notice>
        ) : (
          <div className="flex flex-col gap-2">
            <p className="text-text-2">Your browser opens Google's sign-in page. Afterwards the app makes its Google Drive folder and the website sheet by itself. It can only see files it makes.</p>
            <div>
              <Button
                variant="primary"
                disabled={!d.client}
                busy={busy === "connect"}
                onClick={() =>
                  run("connect", async () => {
                    const r = await post<{ url: string; opened: boolean }>("/api/google/connect");
                    if (!r.opened) window.open(r.url, "_blank");
                    toast("Finish signing in in the browser; this page updates by itself.", "info");
                  })
                }
              >
                <KeyRound className="size-4" /> Sign in with Google
              </Button>
            </div>
            {d.client && (
              <details className="text-[13px]">
                <summary className="cursor-pointer text-text-2">If Google says “Access blocked: … has not completed the Google verification process”</summary>
                <p className="mt-2 text-text-2">
                  The sign-in app is still in Testing. In Google Cloud, open <Ext href="https://console.cloud.google.com/auth/audience">Audience</Ext> for the same project, press <strong>Publish app</strong> → <strong>Confirm</strong>, then sign in again. (Adding the account under <strong>Test users</strong> also works, but Google then signs the app out every 7 days.)
                </p>
              </details>
            )}
          </div>
        ),
      )}
      {step(
        3,
        "Drive folders",
        !!s.root_folder_id,
        <div className="flex flex-wrap items-center gap-2">
          {s.root_folder_id ? <span>Folder “{s.root_folder_name}” with Vehicles, Backups and Archive inside.</span> : <span className="text-text-2">Made for you when you sign in: a folder for photos, documents and backups.</span>}
          <Button size="sm" disabled={!d.connected} busy={busy === "folders"} onClick={() => run("folders", () => post("/api/google/folders", {}), "Folders ready")}>{s.root_folder_id ? "Check folders" : "Create folders"}</Button>
          <Button size="sm" variant="ghost" disabled={!s.root_folder_id} busy={busy === "test-drive"} onClick={() => test("drive")}>Test</Button>
          {result.drive && <Badge tone={result.drive.ok ? "green" : "red"}>{result.drive.message}</Badge>}
        </div>,
      )}
      {step(
        4,
        "Website inventory sheet",
        !!s.spreadsheet_id,
        <div className="flex flex-col gap-2">
          {s.spreadsheet_id ? (
            <p>
              <a className="text-accent-ink underline" target="_blank" rel="noreferrer" href={`https://docs.google.com/spreadsheets/d/${s.spreadsheet_id}/edit`}>{s.spreadsheet_name || "Inventory sheet"} <ExternalLink className="inline size-3" /></a>, tab “{s.sheet_title}”. Point the PitStop / BOLT ON collection at this sheet.
            </p>
          ) : (
            <p className="text-text-2">Made for you when you sign in, with the website's columns. You then point the website's collection at it (see docs/BOLT_ON.md).</p>
          )}
          <div className="flex flex-wrap items-center gap-2">
            {!s.spreadsheet_id && <Button size="sm" disabled={!d.connected} busy={busy === "sheet"} onClick={() => run("sheet", () => post("/api/google/sheet", {}), "Sheet created")}><FileSpreadsheet className="size-3.5" /> Create sheet</Button>}
            <Button size="sm" disabled={!s.spreadsheet_id} busy={busy === "test-sheet"} onClick={() => test("sheet")}>Test</Button>
            <Button size="sm" disabled={!s.spreadsheet_id} onClick={() => setMapping(true)}>Columns</Button>
            <Button size="sm" disabled={!s.spreadsheet_id} busy={busy === "preview"} onClick={() => run("preview", async () => setPreview(await get<Preview>("/api/google/preview")))}>Preview next sync</Button>
            <a className="inline-flex h-8 items-center gap-1 rounded-lg px-2.5 text-[13px] hover:bg-hover" href="/api/templates/sheet.csv"><Download className="size-3.5" /> Template CSV</a>
            {result.sheet && <Badge tone={result.sheet.ok ? "green" : "red"}>{result.sheet.message}</Badge>}
          </div>
          {s.last_error && <Notice tone="danger">Last problem: {s.last_error}</Notice>}
        </div>,
      )}
      {mapping && <MappingDialog onClose={() => setMapping(false)} />}
      {preview && <PreviewDialog p={preview} onClose={() => setPreview(null)} />}
    </ol>
  );
}

function MappingDialog({ onClose }: { onClose: () => void }) {
  const toast = useToast();
  const q = useQuery({ queryKey: ["mapping"], queryFn: () => get<{ mapping: [string, string][]; fields: [string, string][]; template: string[] }>("/api/google/mapping") });
  const [m, setM] = useState<[string, string][] | null>(null);
  useEffect(() => {
    if (q.data && !m) setM(q.data.mapping);
  }, [q.data, m]);
  const save = async () => {
    try {
      await put("/api/google/mapping", m!.filter(([, c]) => c.trim()));
      toast("Columns saved; listed vehicles will be rewritten");
      onClose();
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  return (
    <Modal open wide title="Sheet columns" onClose={onClose} footer={<><Button onClick={onClose}>Cancel</Button><Button variant="primary" onClick={save}>Save</Button></>}>
      <p className="mb-3 text-text-2">Which column each public value goes in. Costs, notes and other private details can't be published.</p>
      {!m || !q.data ? <Spinner /> : (
        <div className="grid gap-2 sm:grid-cols-2">
          {q.data.fields.map(([f, label]) => {
            const cur = m.find(([x]) => x === f)?.[1] ?? "";
            return (
              <label key={f} className="flex items-center gap-2">
                <span className="w-40 shrink-0 text-[13px]">{label}</span>
                <input className="field" value={cur} placeholder="(not written)" onChange={(e) => setM([...m.filter(([x]) => x !== f), [f, e.target.value]])} />
              </label>
            );
          })}
        </div>
      )}
    </Modal>
  );
}

function PreviewDialog({ p, onClose }: { p: Preview; onClose: () => void }) {
  return (
    <Modal open wide title="What the next sync would change" onClose={onClose}>
      <div className="flex flex-col gap-3">
        <p>The sheet has {p.row_count} row{p.row_count === 1 ? "" : "s"}. Nothing has been changed.</p>
        {p.missing_columns.length > 0 && <Notice tone="warn">Columns the app writes but the sheet doesn't have (they'll be added): {p.missing_columns.join(", ")}</Notice>}
        {p.unmapped_columns.length > 0 && <Notice>Columns the app leaves alone: {p.unmapped_columns.join(", ")}</Notice>}
        {p.changes.length === 0 ? <p className="text-text-2">No differences.</p> : (
          <table className="data">
            <thead><tr><th>Stock</th><th>Column</th><th>Now</th><th>Would be</th></tr></thead>
            <tbody>
              {p.changes.slice(0, 300).map(([s, c, a, b], i) => (
                <tr key={i}><td>{s}</td><td>{c}</td><td className="max-w-60 truncate">{a}</td><td className="max-w-60 truncate">{b}</td></tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
    </Modal>
  );
}

// ---------------------------------------------------------------- users

function UsersSection({ session }: { session: Session }) {
  const toast = useToast();
  const q = useQuery({ queryKey: ["users"], queryFn: () => get<{ users: User[]; roles: string[]; permissions: [string, string][] }>("/api/users") });
  const sessions = useQuery({ queryKey: ["sessions"], queryFn: () => get<SessionRow[]>("/api/sessions") });
  const [edit, setEdit] = useState<User | "new" | null>(null);
  const revoke = async (id: string) => {
    try {
      await del(`/api/sessions/${id}`);
      void sessions.refetch();
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  if (q.isLoading) return <Spinner />;
  if (q.error) return <ErrorBox error={q.error} retry={q.refetch} />;
  return (
    <div className="flex flex-col gap-4">
      <div><Button variant="primary" onClick={() => setEdit("new")}>Add user</Button></div>
      <table className="data">
        <thead><tr><th>Name</th><th>Username</th><th>Role</th><th>Last sign-in</th><th /></tr></thead>
        <tbody>
          {q.data!.users.map((u) => (
            <tr key={u.id} className={u.active ? "" : "opacity-60"}>
              <td>{u.display_name} {!u.active && <Badge>Off</Badge>}</td>
              <td>{u.username}</td>
              <td>{u.role}</td>
              <td>{when(u.last_login_at)}</td>
              <td><Button size="sm" onClick={() => setEdit(u)}>Edit</Button></td>
            </tr>
          ))}
        </tbody>
      </table>
      <h3 className="font-semibold">Signed-in devices</h3>
      <table className="data">
        <thead><tr><th>User</th><th>Device</th><th>From</th><th>Last seen</th><th /></tr></thead>
        <tbody>
          {(sessions.data ?? []).map((s) => (
            <tr key={s.id}>
              <td>{s.username}</td>
              <td className="max-w-72 truncate text-[12px]" title={s.user_agent}>{s.user_agent}</td>
              <td>{s.ip}</td>
              <td>{when(s.last_seen_at)}</td>
              <td><Button size="sm" variant="ghost" onClick={() => revoke(s.id)}>Sign out</Button></td>
            </tr>
          ))}
        </tbody>
      </table>
      {edit && <UserDialog user={edit === "new" ? null : edit} roles={q.data!.roles} perms={q.data!.permissions} self={session.user.id} onClose={() => (setEdit(null), void q.refetch(), void sessions.refetch())} />}
    </div>
  );
}

const ROLE_LABEL: Record<string, string> = { admin: "Administrator", manager: "Inventory manager", employee: "Employee", viewer: "Viewer (read only)" };

function UserDialog({ user, roles, perms, self, onClose }: { user: User | null; roles: string[]; perms: [string, string][]; self: string; onClose: () => void }) {
  const toast = useToast();
  const [f, setF] = useState({ username: user?.username ?? "", display_name: user?.display_name ?? "", role: user?.role ?? "employee", password: "", active: user?.active ?? true, must_change_password: true, overrides: user?.overrides ?? {} });
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true);
    try {
      if (user) {
        await put(`/api/users/${user.id}`, {
          display_name: f.display_name,
          role: f.role !== user.role ? f.role : undefined,
          active: f.active !== user.active ? f.active : undefined,
          password: f.password || undefined,
          must_change_password: f.password ? f.must_change_password : undefined,
          overrides: JSON.stringify(f.overrides) !== JSON.stringify(user.overrides) ? f.overrides : undefined,
        });
      } else await post("/api/users", { username: f.username, display_name: f.display_name, role: f.role, password: f.password, must_change_password: f.must_change_password });
      toast("Saved");
      onClose();
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy(false);
    }
  };
  const tri = (p: string) => (p in f.overrides ? (f.overrides[p] ? "allow" : "deny") : "role");
  return (
    <Modal open title={user ? `Edit ${user.display_name}` : "Add user"} onClose={onClose} footer={<><Button onClick={onClose}>Cancel</Button><Button variant="primary" busy={busy} onClick={save}>Save</Button></>}>
      <div className="flex flex-col gap-3">
        {!user && <TextInput label="Username" value={f.username} onChange={(v) => setF({ ...f, username: v.toLowerCase() })} autoCapitalize="none" />}
        <TextInput label="Name" value={f.display_name} onChange={(v) => setF({ ...f, display_name: v })} />
        <Select label="Role" value={f.role} onChange={(v) => setF({ ...f, role: v })} options={roles.map((r) => [r, ROLE_LABEL[r] ?? r] as [string, string])} />
        <TextInput label={user ? "New password (leave empty to keep)" : "Password"} type="password" autoComplete="new-password" value={f.password} onChange={(v) => setF({ ...f, password: v })} hint="At least 10 characters." />
        {f.password && <Check label="They must choose their own password at next sign-in" checked={f.must_change_password} onChange={(v) => setF({ ...f, must_change_password: v })} />}
        {user && user.id !== self && <Check label="Account active" hint="Turning it off signs them out everywhere." checked={f.active} onChange={(v) => setF({ ...f, active: v })} />}
        {user && (
          <details>
            <summary className="cursor-pointer font-medium">Permission exceptions</summary>
            <div className="mt-2 flex flex-col gap-1">
              {perms.map(([p, label]) => (
                <label key={p} className="flex items-center justify-between gap-2 text-[13px]">
                  <span>{label}</span>
                  <select
                    className="field max-w-36"
                    value={tri(p)}
                    onChange={(e) => {
                      const o = { ...f.overrides };
                      if (e.target.value === "role") delete o[p];
                      else o[p] = e.target.value === "allow";
                      setF({ ...f, overrides: o });
                    }}
                  >
                    <option value="role">From role</option>
                    <option value="allow">Allow</option>
                    <option value="deny">Deny</option>
                  </select>
                </label>
              ))}
            </div>
          </details>
        )}
      </div>
    </Modal>
  );
}

// ---------------------------------------------------------------- updates + diagnostics

type UpdateInfo = { current: string; available: string | null; notes: string | null; date: string | null; size: number | null; downloaded: boolean };

function UpdatesSection() {
  const toast = useToast();
  const [info, setInfo] = useState<UpdateInfo | null>(null);
  const [busy, setBusy] = useState("");
  const check = async () => {
    setBusy("check");
    try {
      setInfo(await get<UpdateInfo>("/api/updates"));
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };
  const install = async () => {
    if (!confirm("Install the update now? A backup is made first and the app restarts. Phones lose their connection for a moment.")) return;
    setBusy("install");
    try {
      await post("/api/updates/install");
      toast("Installing… the app restarts by itself.", "info");
    } catch (e) {
      toast(errText(e), "danger");
      setBusy("");
    }
  };
  return (
    <div className="flex flex-col gap-3">
      <div><Button busy={busy === "check"} onClick={check}><RefreshCw className="size-4" /> Check for updates</Button></div>
      {info && (info.available ? (
        <div className="rounded-xl border border-border p-4">
          <p className="font-semibold">Version {info.available} is available (you have {info.current}).</p>
          {info.notes && <pre className="mt-2 max-h-60 overflow-auto whitespace-pre-wrap text-[13px] text-text-2">{info.notes}</pre>}
          <Button className="mt-3" variant="primary" busy={busy === "install"} onClick={install}>Back up and install</Button>
        </div>
      ) : <Notice tone="success">You have the latest version ({info.current}).</Notice>)}
      <p className="text-[12px] text-text-3">Updates come from GitHub Releases and are installed only if signed with this app's update key.</p>
    </div>
  );
}

function DiagnosticsSection() {
  const q = useQuery({ queryKey: ["diagnostics"], queryFn: () => get<Record<string, unknown>>("/api/diagnostics") });
  if (q.isLoading) return <Spinner label="Checking…" />;
  if (q.error) return <ErrorBox error={q.error} retry={q.refetch} />;
  const text = JSON.stringify(q.data, null, 2);
  return (
    <div className="flex flex-col gap-2">
      <div className="flex gap-2">
        <Button size="sm" onClick={() => q.refetch()}><RefreshCw className="size-3.5" /> Run again</Button>
        <Button size="sm" onClick={() => navigator.clipboard?.writeText(text)}><Copy className="size-3.5" /> Copy</Button>
      </div>
      <pre className="max-h-[60vh] overflow-auto rounded-lg bg-panel-2 p-3 text-[12px]">{text}</pre>
      <p className="text-[12px] text-text-3">Contains no passwords or Google tokens. Safe to send to whoever supports the app.</p>
    </div>
  );
}

// ---------------------------------------------------------------- import

type ImportRow = { line: number; action: string; message: string; stock_number: string; vin: string; title: string; photos: string[] };

function ImportSection({ session }: { session: Session }) {
  const toast = useToast();
  const qc = useQueryClient();
  const [file, setFile] = useState<File | null>(null);
  const [opts, setOpts] = useState({ mapping: [] as string[], duplicates: "skip", import_costs: false });
  const [prev, setPrev] = useState<{ headers: string[]; mapping: string[]; fields: string[]; rows: ImportRow[] } | null>(null);
  const [busy, setBusy] = useState("");
  const send = async (path: string, o = opts) => {
    const fd = new FormData();
    fd.append("options", JSON.stringify(o));
    fd.append("file", file!, file!.name);
    return api(path, { form: fd });
  };
  const preview = async (o = opts) => {
    setBusy("preview");
    try {
      const p = (await send("/api/import/preview", o)) as typeof prev;
      setPrev(p);
      setOpts({ ...o, mapping: p!.mapping });
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };
  const commit = async () => {
    setBusy("commit");
    try {
      const r = (await send("/api/import/commit")) as { created: number; updated: number; skipped: number };
      toast(`Imported: ${r.created} new, ${r.updated} updated, ${r.skipped} skipped. Photos download in the background.`);
      setPrev(null);
      setFile(null);
      qc.invalidateQueries({ queryKey: ["vehicles"] });
    } catch (e) {
      toast(errText(e), "danger");
    } finally {
      setBusy("");
    }
  };
  const counts = prev?.rows.reduce<Record<string, number>>((a, r) => ((a[r.action] = (a[r.action] ?? 0) + 1), a), {});
  return (
    <div className="flex flex-col gap-3">
      <p className="text-text-2">Bring in vehicles from a CSV or Excel file — for example, a download of the current website sheet. Nothing is saved until you press Import.</p>
      <div className="flex flex-wrap items-end gap-2">
        <label className="inline-flex h-10 cursor-pointer items-center gap-1.5 rounded-lg border border-border-strong px-3.5 font-medium hover:bg-hover">
          <Upload className="size-4" /> {file ? file.name : "Choose file"}
          <input type="file" accept=".csv,.xlsx,.xls,.ods" className="sr-only" onChange={(e) => (setFile(e.target.files?.[0] ?? null), setPrev(null), setOpts({ ...opts, mapping: [] }))} />
        </label>
        <Select label="Already in inventory" value={opts.duplicates} onChange={(v) => setOpts({ ...opts, duplicates: v })} options={[["skip", "Skip it"], ["update", "Update it"]]} />
        {can(session, "vehicles.costs") && <Check label="Import cost columns" checked={opts.import_costs} onChange={(v) => setOpts({ ...opts, import_costs: v })} />}
        <Button disabled={!file} busy={busy === "preview"} onClick={() => preview()}>Preview</Button>
      </div>
      {prev && (
        <>
          <details open>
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
            <Button className="mt-2" size="sm" onClick={() => preview(opts)}>Update preview</Button>
          </details>
          <p>
            {counts?.create ?? 0} new · {counts?.update ?? 0} update · {counts?.skip ?? 0} skip · <span className={counts?.error ? "text-danger" : ""}>{counts?.error ?? 0} with problems</span>
          </p>
          <div className="max-h-80 overflow-auto rounded-lg border border-border">
            <table className="data">
              <thead><tr><th>Line</th><th>Action</th><th>Stock</th><th>VIN</th><th>Vehicle</th><th>Note</th></tr></thead>
              <tbody>
                {prev.rows.map((r) => (
                  <tr key={r.line}>
                    <td>{r.line}</td>
                    <td><Badge tone={r.action === "error" ? "red" : r.action === "create" ? "green" : r.action === "update" ? "blue" : "gray"}>{r.action}</Badge></td>
                    <td>{r.stock_number}</td><td className="font-mono text-[12px]">{r.vin}</td><td>{r.title}</td><td className="text-[13px] text-text-2">{r.message}{r.photos.length ? ` ${r.photos.length} photo(s)` : ""}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <div><Button variant="primary" busy={busy === "commit"} disabled={!counts?.create && !counts?.update} onClick={commit}>Import</Button></div>
          <p className="text-[12px] text-text-3">Imported vehicles start unpublished, so nothing reaches the website until someone publishes it.</p>
        </>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- page

export default function Settings({ session }: { session: Session }) {
  const admin = can(session, "settings.manage");
  const tabs: [string, string, ReactNode, boolean][] = [
    ["dealership", "Dealership", <DealershipSection />, admin],
    ["app", "Application", <AppSection />, admin],
    ["network", "Phones & network", <NetworkSection />, admin],
    ["website", "Website", <WebsiteSection />, admin],
    ["google", "Google", <GoogleSection />, admin],
    ["users", "Users", <UsersSection session={session} />, can(session, "users.manage")],
    ["import", "Import", <ImportSection session={session} />, can(session, "vehicles.edit")],
    ["updates", "Updates", <UpdatesSection />, can(session, "updates.manage")],
    ["diagnostics", "Diagnostics", <DiagnosticsSection />, admin],
    ["account", "My account", <Account session={session} />, true],
  ];
  const shown = tabs.filter((t) => t[3]);
  return (
    <div className="mx-auto max-w-5xl">
      <PageHeader title="Settings" />
      <nav className="no-print mb-4 flex flex-wrap gap-1 border-b border-border" aria-label="Settings sections">
        {shown.map(([k, label]) => (
          <NavLink key={k} to={`/settings/${k}`} className={({ isActive }) => cx("-mb-px border-b-2 px-3 py-2 text-[14px]", isActive ? "border-accent font-semibold text-accent-ink" : "border-transparent text-text-2 hover:text-text")}>
            {label}
          </NavLink>
        ))}
      </nav>
      <Routes>
        {shown.map(([k, label, el]) => <Route key={k} path={k} element={<Card title={label}>{el}</Card>} />)}
        <Route path="*" element={<Navigate to={shown[0][0]} replace />} />
      </Routes>
    </div>
  );
}

function Account({ session }: { session: Session }) {
  const toast = useToast();
  const [cur, setCur] = useState("");
  const [nw, setNw] = useState("");
  const save = async () => {
    try {
      await api("/api/password", { body: { current: cur, new: nw } });
      toast("Password changed. Other devices were signed out.");
      setCur("");
      setNw("");
    } catch (e) {
      toast(errText(e), "danger");
    }
  };
  return (
    <div className="flex max-w-sm flex-col gap-3">
      <p>Signed in as <strong>{session.user.display_name}</strong> ({session.user.username}, {ROLE_LABEL[session.user.role] ?? session.user.role}).</p>
      <TextInput label="Current password" type="password" autoComplete="current-password" value={cur} onChange={setCur} />
      <TextInput label="New password" type="password" autoComplete="new-password" value={nw} onChange={setNw} hint="At least 10 characters." />
      <div><Button variant="primary" disabled={!cur || nw.length < 10} onClick={save}>Change password</Button></div>
    </div>
  );
}
