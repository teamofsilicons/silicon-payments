// Talking to the Silicon Payments server, the address bar, and how money and dates are written.
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { ACCOUNTS_URL, DEVELOPERS_URL } from "../endpoints";

/** The Silicon Payments server, chosen when the site is built (vite.config.ts). */
const BACKEND: string = import.meta.env.SILICON_PAYMENTS_BACKEND_URL;

export class ApiError extends Error {
  constructor(
    public status: number,
    public code: string,
    message: string,
    public hint?: string,
    public data?: any,
  ) {
    super(message);
  }
}

/** One call. Every change carries an idempotency key, so a retry of the same request never does it twice. */
export async function api<T = any>(path: string, method = "GET", body?: unknown, key?: string): Promise<T> {
  const headers: Record<string, string> = { accept: "application/json" };
  // The sign-in is a cookie of the server, which is at another address than this page.
  const init: RequestInit = { method, credentials: "include", headers };
  if (method !== "GET") {
    headers["content-type"] = "application/json";
    headers["idempotency-key"] = key ?? crypto.randomUUID();
    init.body = JSON.stringify(body ?? {});
  }
  const response = await fetch(BACKEND + path, init).catch(() => {
    throw new ApiError(503, "service_unavailable", "Silicon Payments could not be reached.", "Try again in a moment.");
  });
  const text = await response.text();
  let value: any = null;
  try {
    value = text ? JSON.parse(text) : null;
  } catch {
    // Not JSON: handled as an unexplained answer below.
  }
  if (!response.ok) {
    const e = value?.error ?? {};
    throw new ApiError(response.status, e.code ?? "unexpected_response", e.message ?? `The server answered ${response.status} without an explanation.`, e.hint, e.data);
  }
  if (method !== "GET") window.dispatchEvent(new Event(CHANGED));
  return value as T;
}
/** Said after every change that worked, for what counts things outside the page that made it. */
export const CHANGED = "silicon-payments:changed";

/** Loads a path and keeps what it had while loading again. `null` loads nothing. */
export function useLoad<T = any>(path: string | null) {
  const [state, setState] = useState<{ data?: T; error?: ApiError; loading: boolean; path?: string | null }>({ loading: !!path });
  const [tick, setTick] = useState(0);
  useEffect(() => {
    if (!path) {
      setState({ loading: false });
      return;
    }
    let live = true;
    setState(s => ({ data: s.path === path ? s.data : undefined, loading: true, path }));
    api<T>(path).then(
      data => live && setState({ data, loading: false, path }),
      error => live && setState({ error, loading: false, path }),
    );
    return () => {
      live = false;
    };
  }, [path, tick]);
  const reload = useCallback(() => setTick(t => t + 1), []);
  return { ...state, reload };
}

// ---- the address bar

const moved = new Set<() => void>();
const onMove = (listener: () => void) => {
  moved.add(listener);
  window.addEventListener("popstate", listener);
  return () => {
    moved.delete(listener);
    window.removeEventListener("popstate", listener);
  };
};
const scroller = () => {
  const page = document.getElementById("page");
  // From 900px the page box scrolls, not the window.
  return page && page.scrollHeight > page.clientHeight && getComputedStyle(page).overflowY !== "visible" ? page : document.documentElement;
};
// Back returns to where you were in a list, once the page is long enough again.
// shortcut: rows added with Show Older are not loaded again; keep the loaded lists when people get lost in long ones.
window.addEventListener("popstate", () => {
  const top = history.state?.top;
  if (!top) return;
  const until = performance.now() + 1000;
  const settle = () => {
    const box = scroller();
    box.scrollTop = top;
    if (box.scrollTop < top - 1 && performance.now() < until) requestAnimationFrame(settle);
  };
  requestAnimationFrame(settle);
});
/** Other addresses to show, as the server names them. `developers` is empty where there is no such site. */
export function useLinks() {
  const meta = useLoad<{ accounts_url?: string; developers_url?: string | null; backend_url?: string }>("/v1/meta").data;
  return {
    accounts: meta?.accounts_url ?? ACCOUNTS_URL,
    developers: meta?.developers_url === null ? "" : meta?.developers_url ?? DEVELOPERS_URL,
    backend: meta?.backend_url ?? BACKEND,
  };
}

export function navigate(href: string, replace = false) {
  if (href === location.pathname + location.search) return;
  if (!replace) history.replaceState({ top: scroller().scrollTop }, "");
  history[replace ? "replaceState" : "pushState"](null, "", href);
  moved.forEach(listener => listener());
  // From 900px the page box scrolls, not the window.
  document.getElementById("page")?.scrollTo(0, 0);
  window.scrollTo(0, 0);
}
export const usePath = () => useSyncExternalStore(onMove, () => location.pathname);
export const useQuery = () => new URLSearchParams(useSyncExternalStore(onMove, () => location.search));
/** Where the browser goes to sign in. `choose` opens Silicon Accounts' account chooser: it lists the person's own and work accounts. */
export const signInUrl = (returnTo: string, choose = false) => `${BACKEND}/v1/auth/start?${choose ? "prompt=select_account&" : ""}return_to=${encodeURIComponent(returnTo)}`;
export const signIn = (returnTo = location.pathname + location.search) => location.assign(signInUrl(returnTo));
/** Makes another account signed in on this browser the current one, and opens Home: a full page load, so nothing of the last account stays. */
export const switchAccount = (uuid: string) =>
  // By way of the server: Safari keeps a cookie that came with an answer to a page for 7 days only.
  api("/v1/auth/switch", "POST", { account_uuid: uuid }).then(() => location.assign(`${BACKEND}/v1/auth/keep?return_to=/`));

// ---- live money or pretend money

const MODE = "silicon-payments:mode";
export type Mode = "live" | "test";
export const readMode = (): Mode => (localStorage.getItem(MODE) === "test" ? "test" : "live");
export function setMode(mode: Mode) {
  localStorage.setItem(MODE, mode);
  moved.forEach(listener => listener());
}
export const useMode = () => useSyncExternalStore(onMove, readMode);

// ---- how things are written

const USD = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" });
const USD_SHORT = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD", notation: "compact", maximumFractionDigits: 1 });
export const usd = (cents: number | null | undefined) => USD.format((cents ?? 0) / 100).replace("-", "−");
export const usdShort = (cents: number) => (Math.abs(cents) >= 1_000_000 ? USD_SHORT.format(cents / 100).replace("-", "−") : usd(cents));
/** An amount in the currency it was paid in, from its smallest unit. Yen have none smaller, every other currency Razorpay takes here has 2 decimals. */
export const paid = (minor: number | null | undefined, currency = "USD") =>
  new Intl.NumberFormat(currency === "INR" ? "en-IN" : "en", { style: "currency", currency }).format((minor ?? 0) / (currency === "JPY" ? 1 : 100)); // en-IN groups rupees the Indian way: ₹10,93,169.72
/** Dollars as typed into whole cents, without going through a float's rounding. */
export function cents(dollars: number | string | null | undefined): number | null {
  if (dollars === null || dollars === undefined || dollars === "") return null;
  const value = Math.round(Number(dollars) * 100);
  return Number.isFinite(value) && value >= 0 ? value : null;
}
export const percent = (bps: number | null | undefined) => `${((bps ?? 0) / 100).toFixed((bps ?? 0) % 100 ? 1 : 0)}%`;
const DAY = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric" });
const TIME = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", hour: "numeric", minute: "2-digit" });
export const day = (seconds: number | null | undefined) => (seconds ? DAY.format(seconds * 1000) : "");
export const time = (seconds: number | null | undefined) => (seconds ? TIME.format(seconds * 1000) : "");
const REGION = new Intl.DisplayNames(["en"], { type: "region" });
export function country(code: string | null | undefined) {
  if (!code || code === "??") return "Unknown";
  try {
    return REGION.of(code) ?? code;
  } catch {
    return code;
  }
}
export const flag = (code: string | null | undefined) =>
  code && /^[A-Z]{2}$/.test(code) ? String.fromCodePoint(...[...code].map(c => 0x1f1a5 + c.charCodeAt(0))) : "";
/** `past_due` reads as "Past due". */
export const words = (value: string | null | undefined) => {
  const text = (value ?? "").replace(/[_-]/g, " ").replace(/\btopup\b/, "top-up").replace(/\b(upi|gstin)\b/, name => name.toUpperCase());
  return text.charAt(0).toUpperCase() + text.slice(1);
};
