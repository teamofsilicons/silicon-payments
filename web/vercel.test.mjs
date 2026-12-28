// Which address opens what on Vercel, read from vercel.json: a mistake there can break every page, or /checkout alone.
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { PAYMENTS_BACKEND_URL } from "./endpoints.ts";

const config = JSON.parse(readFileSync(new URL("vercel.json", import.meta.url), "utf8"));
const FILES = ["/index.html", "/logo.svg", "/assets/x.js"];

/** Vercel's order: redirects, then real files, then rewrites, then 404. Only the kinds of patterns vercel.json has. */
function open(address) {
  const [path, query] = address.split("?");
  const match = ({ source }) => new RegExp(`^${source.replace(/:(\w+)\(/g, "(?<$1>")}$`).exec(path);
  for (const rule of config.redirects) {
    const found = match(rule);
    if (found) return `${rule.statusCode} ${rule.destination.replace(/:(\w+)/g, (all, name) => found.groups?.[name] ?? all)}${query ? `?${query}` : ""}`;
  }
  if (path === "/") return "/index.html";
  if (FILES.includes(path)) return path;
  return config.rewrites.find(match)?.destination ?? "404";
}

test("every page opens on a direct visit", () => {
  for (const page of ["/", "/checkout/x", "/checkout/chk_1?paid=1", "/add-money/top_1", "/budgets", "/sell/demo/products/p_1", "/admin/payouts", "/docs/api", "/terms", "/authors", "/healthy", "/apis"])
    assert.equal(open(page), "/index.html", page);
});
test("real files come first, and a missing one is not a page", () => {
  assert.equal(open("/assets/x.js"), "/assets/x.js");
  assert.equal(open("/logo.svg"), "/logo.svg");
  assert.equal(open("/assets/gone.js"), "404");
});
test("a sign-in goes on to the server with everything it carries", () => {
  assert.equal(open("/auth/callback?code=a%2Bb&state=c"), `307 ${PAYMENTS_BACKEND_URL}/v1/auth/callback?code=a%2Bb&state=c`);
  assert.equal(open("/auth/start?return_to=/checkout/x"), `307 ${PAYMENTS_BACKEND_URL}/v1/auth/start?return_to=/checkout/x`);
});
test("the site has no API, and never answers for it", () => {
  for (const path of ["/v1/me", "/v1/razorpay/webhook", "/api/v1/me", "/api/site", "/auth/other", "/healthz", "/readyz"]) assert.equal(open(path), "404", path);
  assert.deepEqual(config.rewrites.map(rule => rule.destination), ["/index.html"]);
  assert.equal(config.functions, undefined);
  assert.equal(existsSync(new URL("api", import.meta.url)), false);
});
