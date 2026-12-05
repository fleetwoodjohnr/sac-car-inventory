// The one way the app talks to the server. Same origin; the session is an HttpOnly cookie and
// every change carries the CSRF token the server gave at sign-in.

import { useEffect } from "react";
import { QueryClient, useQueryClient } from "@tanstack/react-query";

export class ApiError extends Error {
  status: number;
  kind: string;
  field?: string | null;
  constructor(status: number, kind: string, message: string, field?: string | null) {
    super(message);
    this.status = status;
    this.kind = kind;
    this.field = field;
  }
}

let csrf = "";
export const setCsrf = (t: string) => {
  csrf = t;
};

export const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: (n, e) => !(e instanceof ApiError && e.status < 500) && n < 2,
      refetchOnWindowFocus: true,
      staleTime: 15_000,
    },
  },
});

type Opts = { method?: string; body?: unknown; form?: FormData; signal?: AbortSignal };

async function request(path: string, o: Opts = {}): Promise<Response> {
  const method = o.method ?? (o.body !== undefined || o.form ? "POST" : "GET");
  const headers: Record<string, string> = {};
  if (method !== "GET") headers["x-csrf-token"] = csrf;
  let body: BodyInit | undefined;
  if (o.form) body = o.form;
  else if (o.body !== undefined) {
    headers["content-type"] = "application/json";
    body = JSON.stringify(o.body);
  }
  let res: Response;
  try {
    res = await fetch(path, { method, headers, body, credentials: "same-origin", signal: o.signal });
  } catch {
    throw new ApiError(0, "offline", "Can't reach the Inventory Manager. Check that the dealership computer is on and you're on its Wi-Fi.");
  }
  if (!res.ok) {
    let j: { kind?: string; message?: string; field?: string | null } = {};
    try {
      j = await res.json();
    } catch {
      j = { message: (await res.text().catch(() => "")) || res.statusText };
    }
    if (res.status === 401 && path !== "/api/session" && path !== "/api/login") {
      queryClient.setQueryData(["session"], null);
    }
    throw new ApiError(res.status, j.kind ?? "error", j.message ?? `Request failed (${res.status}).`, j.field);
  }
  return res;
}

export async function api<T = unknown>(path: string, o: Opts = {}): Promise<T> {
  const res = await request(path, o);
  const t = res.headers.get("content-type") ?? "";
  return (t.includes("json") ? res.json() : res.text()) as Promise<T>;
}

export async function apiBlob(path: string, o: Opts = {}): Promise<Blob> {
  return (await request(path, o)).blob();
}

export const get = <T>(path: string) => api<T>(path);
export const post = <T>(path: string, body: unknown = {}) => api<T>(path, { method: "POST", body });
export const put = <T>(path: string, body: unknown) => api<T>(path, { method: "PUT", body });
export const del = <T>(path: string) => api<T>(path, { method: "DELETE" });

export function qs(params: Record<string, string | number | boolean | undefined | null>): string {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null && v !== "") p.set(k, String(v));
  const s = p.toString();
  return s ? `?${s}` : "";
}

/** True when the page runs on the dealership computer itself (the desktop window). */
export const isLocal = () => ["127.0.0.1", "localhost", "[::1]"].includes(location.hostname);

/**
 * Show a PDF. On the dealership computer the server opens it in the system viewer (the desktop
 * window can't open tabs, and the viewer prints); if that isn't possible it downloads. Elsewhere
 * a tab is opened right away (browsers only allow that during the tap) and filled when ready.
 */
export async function showPdf(load: () => Promise<Blob>, openHere: () => Promise<unknown>, name: string) {
  if (isLocal()) {
    try {
      await openHere();
    } catch {
      saveBlob(await load(), name);
    }
    return;
  }
  const w = window.open("", "_blank");
  try {
    const url = URL.createObjectURL(await load());
    if (w) w.location.href = url;
    else location.href = url;
  } catch (e) {
    w?.close();
    throw e;
  }
}

/** Save a downloaded file. */
export function saveBlob(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

/** Live updates: refresh what's on screen when anything changes, on any device. */
export function useLiveUpdates(enabled: boolean) {
  const qc = useQueryClient();
  useEffect(() => {
    if (!enabled) return;
    let es: EventSource | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const connect = () => {
      es = new EventSource("/api/events");
      const refresh = (keys: string[][]) => keys.forEach((k) => qc.invalidateQueries({ queryKey: k }));
      es.addEventListener("vehicles", () => refresh([["vehicles"], ["vehicle"], ["dashboard"]]));
      es.addEventListener("sync", () => refresh([["sync"], ["dashboard"], ["vehicle"], ["vehicles"]]));
      es.addEventListener("google", () => refresh([["google"], ["settings"]]));
      es.addEventListener("network", () => refresh([["network"]]));
      es.addEventListener("all", () => qc.invalidateQueries());
      es.onerror = () => {
        es?.close();
        timer = setTimeout(connect, 5000);
      };
    };
    connect();
    return () => {
      es?.close();
      clearTimeout(timer);
    };
  }, [enabled, qc]);
}

// ---------------------------------------------------------------- types (from sac-core)

export type User = {
  id: string;
  username: string;
  display_name: string;
  role: string;
  active: boolean;
  must_change_password: boolean;
  permissions: string[];
  overrides: Record<string, boolean>;
  last_login_at: string | null;
  created_at: string;
};

export type Session = { user: User; csrf: string; setup_complete: boolean; permissions: [string, string][] };

export type Vehicle = {
  id: string;
  stock_number: string;
  vin: string;
  year: number | null;
  make: string;
  model: string;
  trim: string;
  vehicle_type: string;
  body_style: string;
  mileage: number | null;
  exterior_color: string;
  interior_color: string;
  transmission: string;
  drivetrain: string;
  engine: string;
  fuel_type: string;
  doors: number | null;
  condition: string;
  asking_price: string | null;
  purchase_price: string | null;
  recon_cost: string | null;
  other_expenses: string | null;
  sold_price: string | null;
  notes: string;
  listing_title: string;
  short_description: string;
  description: string;
  promo_text: string;
  status: "draft" | "available" | "reserved" | "sold";
  published: boolean;
  web_state: string;
  web_error: string | null;
  page_slug: string | null;
  verified_live_at: string | null;
  synced_at: string | null;
  in_stock_since: string;
  sold_at: string | null;
  archived_at: string | null;
  deleted_at: string | null;
  created_at: string;
  updated_at: string;
  revision: number;
  title: string;
  days_in_inventory: number;
  photo_count: number;
  online_photo_count: number;
  main_photo_id: string | null;
  buyers_guide: "missing" | "generated" | "signed";
  total_investment: string | null;
  estimated_gross: string | null;
};

export type Photo = {
  id: string;
  vehicle_id: string;
  position: number;
  original_name: string;
  width: number;
  height: number;
  rotation: number;
  crop: { x: number; y: number; w: number; h: number } | null;
  public_url: string | null;
  url_verified_at: string | null;
  uploaded: boolean;
  created_at: string;
};

export type Detail = {
  vehicle: Vehicle;
  features: string[];
  specifications: { key: string; value: string; unit: string | null; source: string; verified: number }[];
  overrides: { field: string; value: string; at: string; by: string | null }[];
  price_history: { old_price: string | null; new_price: string | null; changed_at: string; by?: string }[];
  status_history: { old_status: string | null; new_status: string; note: string; changed_at: string; by?: string }[];
  publish_problems: string[];
  photos: Photo[];
  /** NHTSA recalls and safety ratings, as NHTSA sent them; null until looked up. */
  nhtsa: Nhtsa | null;
};

export type Recall = {
  NHTSACampaignNumber: string;
  ReportReceivedDate?: string;
  Component?: string;
  Summary?: string;
  Consequence?: string;
  Remedy?: string;
  parkIt?: boolean;
  parkOutSide?: boolean;
};
export type SafetyRating = {
  VehicleId: number;
  VehicleDescription?: string;
  OverallRating?: string;
  OverallFrontCrashRating?: string;
  FrontCrashDriversideRating?: string;
  OverallSideCrashRating?: string;
  SideCrashDriversideRating?: string;
  RolloverRating?: string;
  RolloverRating2?: string;
};
export type Nhtsa = { recalls: Recall[]; ratings: SafetyRating[]; fetched_at: string };

export type Page<T> = { items: T[]; total: number; page: number; per_page: number };

export type DecodedValue = { key: string; value: string; unit: string | null; source_ref: string };
export type Lookup = {
  id: string;
  vin: string;
  requested_at: string;
  endpoint: string;
  status: string;
  http_status: number | null;
  error_codes: string[];
  error_text: string;
  values: DecodedValue[];
  proposed: Record<string, string | number>;
  suggested_vin: string | null;
  identified: boolean;
  vehicle_id: string | null;
  username: string | null;
  vin_check: { status: string; reason?: string };
  raw_response_id: string | null;
};

export type SyncSummary = { queued: number; running: number; failed: number; photos_pending: number; done_today: number; last_success: string | null; online: boolean | null };
export type Job = {
  id: string;
  kind: string;
  label: string;
  target_id: string;
  target: string | null;
  status: string;
  attempts: number;
  next_attempt_at: string;
  last_error: string | null;
  created_at: string;
  updated_at: string;
};

export type Doc = {
  id: string;
  vehicle_id: string;
  kind: string;
  language: string;
  version: number;
  file_name: string;
  data: Record<string, unknown>;
  drive_file_id: string | null;
  created_by: string | null;
  created_at: string;
};

export type VinHistoryItem = { id: string; vin: string; requested_at: string; status: string; error_text: string; vehicle_id: string | null; vehicle: string | null; username: string | null; summary: string };
export type AuditEntry = { id: string; at: string; username: string; action: string; vehicle_id: string | null; vehicle: string | null; summary: string; before: unknown; after: unknown; ip: string };
export type SessionRow = { id: string; user_id: string; username: string; created_at: string; last_seen_at: string; expires_at: string; ip: string; user_agent: string };

export const can = (s: Session | null | undefined, perm: string) => !!s?.user.permissions.includes(perm);
