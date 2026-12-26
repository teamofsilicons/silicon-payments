// The site's own server code. Pages ask it, and it asks the Silicon Payments server, so a sign-in never leaves its cookie.
// On Vercel it is one function (api/site.ts, see vercel.json); vite.config.ts runs the same one on this machine.
import { PAYMENTS_BACKEND_URL } from "../endpoints.js";

/** Read on every request, never when building, so one build works for any company. */
function backend(): string {
  const set = process.env.SILICON_PAYMENTS_BACKEND_URL?.trim();
  if (!set) return PAYMENTS_BACKEND_URL;
  const url = new URL(set);
  const local = ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname);
  if (url.protocol !== "https:" && !(url.protocol === "http:" && local)) throw new Error("SILICON_PAYMENTS_BACKEND_URL must be https.");
  return url.origin + url.pathname.replace(/\/+$/, "");
}

const answer = (status: number, code: string, message: string, hint: string) =>
  Response.json({ error: { code, message, hint } }, { status, headers: { "cache-control": "no-store", "x-content-type-options": "nosniff" } });

/** What a page may ask for: its data at /api/v1/…, and signing in. Anything else has no answer here. */
function wanted(url: URL): string | null {
  // Vercel adds `sitePath` when it hands a request to the function (vercel.json).
  const given = [url.pathname, url.searchParams.get("sitePath") ?? ""];
  for (const path of given) {
    if (path === "/auth/start" || path === "/auth/callback") return path;
    if (path.startsWith("/api/v1/")) return path.slice("/api".length);
  }
  return null;
}

/** Only this site's own cookies go on: the session, the other accounts on this browser, and a sign-in under way. */
const ours = (cookies: string | null) =>
  (cookies ?? "").split(";").map(c => c.trim()).filter(c => /^sp_(session|accounts|login)=/.test(c)).join("; ");

export async function site(request: Request): Promise<Response> {
  const url = new URL(request.url, "http://localhost");
  const path = wanted(url);
  if (!path) return answer(404, "not_found", "There is no API at this address.", `The Silicon Payments API is at ${backend()}. If this came from silicon-payments, update it.`);
  // Resolved, so nothing like /v1/../ can reach another part of the server.
  const to = new URL(backend() + path);
  if (!to.href.startsWith(`${backend()}/v1/`) && !to.href.startsWith(`${backend()}/auth/`)) return answer(404, "not_found", "There is no API at this address.", "Check the address.");
  url.searchParams.delete("sitePath");
  to.search = url.search;

  const headers = new Headers();
  // The server takes a change only from this site's pages, and knows them by `origin`.
  for (const name of ["accept", "content-type", "idempotency-key", "origin", "user-agent"]) {
    const value = request.headers.get(name);
    if (value) headers.set(name, value);
  }
  const cookies = ours(request.headers.get("cookie"));
  if (cookies) headers.set("cookie", cookies);
  let got: Response;
  try {
    const body = request.method === "GET" || request.method === "HEAD" ? undefined : await request.arrayBuffer();
    got = await fetch(to, { method: request.method, headers, body, redirect: "manual", signal: AbortSignal.timeout(110_000) });
  } catch {
    return answer(503, "service_unavailable", "Silicon Payments could not be reached.", "Try again in a moment.");
  }
  const back = new Headers({ "cache-control": "no-store", "x-content-type-options": "nosniff", "referrer-policy": "no-referrer" });
  for (const name of ["content-type", "location", "idempotent-replayed", "retry-after"]) {
    const value = got.headers.get(name);
    if (value) back.set(name, value);
  }
  for (const cookie of got.headers.getSetCookie()) back.append("set-cookie", cookie);
  return new Response([204, 304].includes(got.status) ? null : await got.arrayBuffer(), { status: got.status, headers: back });
}
