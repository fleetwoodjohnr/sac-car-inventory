import { lazy, Suspense, useEffect, useState } from "react";
import { BrowserRouter, Navigate, NavLink, Route, Routes, useLocation } from "react-router";
import { useQuery } from "@tanstack/react-query";
import { Activity, Car, ClipboardCheck, DatabaseBackup, FileText, Gauge, LogOut, Menu, RefreshCw, ScanLine, Settings as Cog, Tag, X } from "lucide-react";
import { ApiError, api, can, get, post, setCsrf, useLiveUpdates, type Session, type SyncSummary } from "./api";
import { Badge, Button, Spinner, cx } from "./ui";
import Login from "./pages/Login";

const Dashboard = lazy(() => import("./pages/Dashboard"));
const Inventory = lazy(() => import("./pages/Inventory"));
const VehiclePage = lazy(() => import("./pages/Vehicle"));
const VinPage = lazy(() => import("./pages/Vin"));
const Documents = lazy(() => import("./pages/Documents"));
const SyncPage = lazy(() => import("./pages/Sync"));
const ActivityPage = lazy(() => import("./pages/Activity"));
const Backups = lazy(() => import("./pages/Backups"));
const Settings = lazy(() => import("./pages/Settings"));
const Setup = lazy(() => import("./pages/Setup"));

export type SetupStatus = { needs_admin: boolean; setup_complete: boolean; local: boolean; version: string };

function useTheme(theme: string | undefined) {
  useEffect(() => {
    const apply = () => {
      const dark = theme === "dark" || ((!theme || theme === "system") && matchMedia("(prefers-color-scheme: dark)").matches);
      document.documentElement.dataset.theme = dark ? "dark" : "light";
    };
    apply();
    const m = matchMedia("(prefers-color-scheme: dark)");
    m.addEventListener("change", apply);
    return () => m.removeEventListener("change", apply);
  }, [theme]);
}

export default function App() {
  const setup = useQuery({ queryKey: ["setup"], queryFn: () => get<SetupStatus>("/api/setup") });
  const session = useQuery({
    queryKey: ["session"],
    queryFn: async () => {
      try {
        const s = await get<Session>("/api/session");
        setCsrf(s.csrf);
        return s;
      } catch (e) {
        if (e instanceof ApiError && e.status === 401) return null;
        throw e;
      }
    },
    staleTime: 60_000,
  });
  const theme = useQuery({ queryKey: ["settings"], queryFn: () => get<{ app: { theme: string } }>("/api/settings"), enabled: !!session.data });
  useTheme(theme.data?.app.theme);
  useLiveUpdates(!!session.data);

  if (setup.isLoading || session.isLoading) return <Spinner />;
  if (setup.error || session.error)
    return (
      <div className="mx-auto max-w-md p-8">
        <h1 className="text-xl font-semibold">Can't reach the Inventory Manager</h1>
        <p className="mt-2 text-text-2">{String((setup.error ?? session.error) as Error)}</p>
        <Button className="mt-4" onClick={() => location.reload()}>
          Try again
        </Button>
      </div>
    );
  const s = session.data;
  const st = setup.data!;
  return (
    <BrowserRouter>
      <Suspense fallback={<Spinner />}>
        {!s ? (
          st.needs_admin ? (
            <Setup status={st} session={null} />
          ) : (
            <Login />
          )
        ) : !s.setup_complete && can(s, "settings.manage") ? (
          <Setup status={st} session={s} />
        ) : (
          <Shell session={s} />
        )}
      </Suspense>
    </BrowserRouter>
  );
}

const NAV: { to: string; label: string; icon: typeof Car; perm?: string }[] = [
  { to: "/", label: "Dashboard", icon: Gauge },
  { to: "/inventory", label: "Inventory", icon: Car },
  { to: "/sold", label: "Sold", icon: Tag },
  { to: "/vin", label: "VIN Lookups", icon: ScanLine },
  { to: "/documents", label: "Buyer's Guides", icon: FileText, perm: "documents.generate" },
  { to: "/sync", label: "Synchronization", icon: RefreshCw },
  { to: "/activity", label: "Activity Log", icon: Activity, perm: "audit.view" },
  { to: "/backups", label: "Backups", icon: DatabaseBackup, perm: "backups.manage" },
  { to: "/settings", label: "Settings", icon: Cog },
];

function Shell({ session }: { session: Session }) {
  const [open, setOpen] = useState(false);
  const loc = useLocation();
  useEffect(() => setOpen(false), [loc.pathname]);
  const sync = useQuery({ queryKey: ["sync", "summary"], queryFn: () => get<{ summary: SyncSummary }>("/api/sync?status=none"), refetchInterval: 30_000 });
  const sum = sync.data?.summary;
  const logout = async () => {
    await post("/api/logout").catch(() => {});
    location.href = "/";
  };
  const nav = (
    <nav className="flex flex-col gap-0.5 p-2" aria-label="Main">
      {NAV.filter((n) => !n.perm || can(session, n.perm)).map((n) => (
        <NavLink
          key={n.to}
          to={n.to}
          end={n.to === "/"}
          className={({ isActive }) => cx("flex items-center gap-2.5 rounded-lg px-3 py-2 text-side-text hover:bg-side-2", isActive && "bg-side-2 font-semibold text-white")}
        >
          <n.icon className="size-[18px]" aria-hidden />
          <span className="flex-1">{n.label}</span>
          {n.to === "/sync" && sum && sum.failed > 0 && <Badge tone="red">{sum.failed}</Badge>}
          {n.to === "/sync" && sum && sum.failed === 0 && sum.queued + sum.running > 0 && <Badge tone="amber">{sum.queued + sum.running}</Badge>}
        </NavLink>
      ))}
    </nav>
  );
  const side = (
    <div className="flex h-full flex-col bg-side">
      <div className="px-4 py-4">
        <div className="rounded-lg bg-white px-2.5 py-2">
          <img src="/brand/surratt-logo-horizontal.jpg" alt="Surratt Auto Center" className="w-full" />
        </div>
        <div className="mt-1.5 text-[12px] tracking-wide text-side-text/80 uppercase">Inventory Manager</div>
      </div>
      <div className="flex-1 overflow-auto">{nav}</div>
      <div className="border-t border-white/10 p-3 text-[13px] text-side-text">
        <div className="mb-2 truncate">
          {session.user.display_name} <span className="text-side-text/70">· {session.user.role}</span>
        </div>
        <button className="flex items-center gap-2 rounded-md px-2 py-1 hover:bg-side-2" onClick={logout}>
          <LogOut className="size-4" aria-hidden /> Sign out
        </button>
      </div>
    </div>
  );
  return (
    <div className="flex h-full">
      <aside className="no-print hidden w-60 shrink-0 lg:block">{side}</aside>
      {open && (
        <div className="fixed inset-0 z-40 flex lg:hidden">
          <div className="w-64">{side}</div>
          <button className="flex-1 bg-black/40" aria-label="Close menu" onClick={() => setOpen(false)} />
        </div>
      )}
      <div className="flex min-w-0 flex-1 flex-col">
        <header className="no-print flex items-center gap-2 border-b border-border bg-panel px-3 py-2 lg:hidden">
          <Button variant="ghost" size="sm" aria-label="Menu" onClick={() => setOpen(true)}>
            {open ? <X className="size-5" /> : <Menu className="size-5" />}
          </Button>
          <img src="/brand/surratt-mark.png" alt="" className="size-7" />
          <span className="font-semibold">Surratt Auto Inventory</span>
        </header>
        {session.user.must_change_password && <ChangePasswordBanner />}
        {can(session, "updates.manage") && <UpdateBanner />}
        <main className="min-w-0 flex-1 overflow-auto p-3 sm:p-5">
          <Suspense fallback={<Spinner />}>
            <Routes>
              <Route path="/" element={<Dashboard session={session} />} />
              <Route path="/inventory" element={<Inventory session={session} view="active" />} />
              <Route path="/sold" element={<Inventory session={session} view="sold" />} />
              <Route path="/archived" element={<Inventory session={session} view="archived" />} />
              <Route path="/vehicles/:id" element={<VehiclePage session={session} />} />
              <Route path="/vin" element={<VinPage session={session} />} />
              <Route path="/documents" element={<Documents session={session} />} />
              <Route path="/sync" element={<SyncPage session={session} />} />
              <Route path="/activity" element={<ActivityPage />} />
              <Route path="/backups" element={<Backups />} />
              <Route path="/settings/*" element={<Settings session={session} />} />
              <Route path="*" element={<Navigate to="/" replace />} />
            </Routes>
          </Suspense>
        </main>
      </div>
    </div>
  );
}

function ChangePasswordBanner() {
  const [cur, setCur] = useState("");
  const [nw, setNw] = useState("");
  const [err, setErr] = useState("");
  const save = async () => {
    try {
      await api("/api/password", { body: { current: cur, new: nw } });
      location.reload();
    } catch (e) {
      setErr((e as Error).message);
    }
  };
  return (
    <div className="no-print flex flex-wrap items-end gap-2 border-b border-warn/30 bg-warn-soft px-4 py-3">
      <ClipboardCheck className="size-5 text-warn" aria-hidden />
      <span className="font-medium">Choose your own password to continue.</span>
      <input className="field max-w-48" type="password" placeholder="Current password" value={cur} onChange={(e) => setCur(e.target.value)} autoComplete="current-password" />
      <input className="field max-w-48" type="password" placeholder="New password (10+ characters)" value={nw} onChange={(e) => setNw(e.target.value)} autoComplete="new-password" />
      <Button variant="primary" onClick={save}>
        Save
      </Button>
      {err && <span className="text-danger">{err}</span>}
    </div>
  );
}

/** Settings → Application → "Check for updates automatically": once per session, administrators. */
function UpdateBanner() {
  const settings = useQuery({ queryKey: ["settings"], queryFn: () => get<{ app: { update_auto_check: boolean } }>("/api/settings") });
  const on = settings.data?.app.update_auto_check ?? false;
  const u = useQuery({
    queryKey: ["updates", "auto"],
    queryFn: () => get<{ current: string; available: string | null }>("/api/updates"),
    enabled: on,
    retry: false,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
  if (!on || !u.data?.available) return null;
  return (
    <div className="no-print flex flex-wrap items-center gap-2 border-b border-info/25 bg-info-soft px-4 py-2">
      Version {u.data.available} is available (you have {u.data.current}).
      <NavLink to="/settings/updates" className="font-medium underline">
        Install from Settings → Updates
      </NavLink>
    </div>
  );
}
