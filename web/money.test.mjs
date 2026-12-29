// What a person writes in an amount field, against what the site would send. The whole built site runs in Chrome with a server
// made up here: an amount that can be read in two ways ("10,50") must never leave the page, and every other one must leave as it is shown.
// It needs Google Chrome. Nothing here can reach a real server: every other address is refused.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { chromium } from "playwright-core";
import { build, preview } from "vite";

const BACKEND = "https://backend.invalid";
const UNCLEAR = "This amount can be read in two ways. Write it like 1234.50.";
const LATER = Math.floor(Date.now() / 1000) + 20 * 86_400;

const account = { id: "c:ana", uuid: "u-ana", display_name: "Ana" };
const silicon = { holder: "u-bot", holder_id: "si:bot", holder_name: "Bot" };
const budget = { ...silicon, id: "b1", kind: "shared", cadence: "once", status: "active", amount_cents: 2000, left_cents: 2000, held_cents: 0, max_payment_cents: 700, approval_above_cents: 700, scope: "everywhere", scope_apps: [] };
const sale = { id: "pay_1", kind: "one_time", description: "Poster", cents: 4000, refunded_cents: 0, fee_cents: 200, fee_refunded_cents: 0, fee_bps: 500, app_id: "shop", buyer: "u-bob", buyer_id: "c:bob", buyer_name: "Bob", buyer_kind: "carbon", country: "US", mode: "live", created_at: 1, earnings_state: "available", metadata: {} };
const seller = { seller: { status: "approved", agreement_at: 1 }, branding: { name: "Shop" } };

/** What the made-up server answers to a GET, by address. Anything else is an empty list. */
const answers = {
  "/v1/me": () => ({ account, kind: "carbon", custodian: null, org: null, admin: true }),
  "/v1/meta": () => ({}),
  "/v1/auth/accounts": () => ({ accounts: [] }),
  "/v1/balance": () => ({ view: "balance", country: "IN", owner: account, cents: 9000, spendable_cents: 9000, total_cents: 9000, set_aside: [], app_funds: [], limits: {} }),
  "/v1/quote": query => ({ cents: Number(query.get("cents")), country: query.get("country"), currency: "INR", fx_rate: 85, paid_minor: Number(query.get("cents")) * 100, tax_minor: 0 }),
  "/v1/auto-topup": () => ({ auto_topup: { status: "active", cents: 2500, max_minor: 9_000_000, next_at: LATER } }),
  "/v1/budgets": () => ({ items: [budget], without_budget: [], balance_cents: 9000, limits: { max_payment_cents: 700, approval_above_cents: 700, allow_passing: false } }),
  "/v1/requests": () => ({ items: [{ id: "r1", silicon: "u-bot", silicon_id: "si:bot", kind: "money", cents: 700, status: "open", note: "", created_at: 1, expires_at: LATER }] }),
  "/v1/org/spending": () => ({ by_day: [], by_member: [], by_app: [] }),
  "/v1/admin/list/payments": () => ({ items: [sale] }),
  "/v1/checkouts/chk_1": () => ({ checkout: { id: "chk_1", name: "Poster", cents: 900, app_id: "shop", mode: "live", status: "open", kind: "payment" }, seller: { name: "Shop" }, funding: { signed_in: true, have_cents: 200, short_cents: 700, min_charge_cents: 100, can_add_money: true, country: "IN", pays_from: "balance", account: "c:ana" } }),
  "/v1/apps/shop/seller": () => seller,
  "/v1/apps/shop/payments/pay_1": () => ({ payment: sale, breakdown: [], activity: [], hold: { note: "", available_at: 1 }, refunds: [] }),
};
const orgAdmin = { "/v1/me": () => ({ ...answers["/v1/me"](), org: { org_id: "o1", name: "Org", admin: true } }) };
const pretend = { "/v1/checkouts/chk_1": () => { const c = answers["/v1/checkouts/chk_1"](); return { ...c, checkout: { ...c.checkout, mode: "test" } }; } };
const spender = {
  "/v1/me": () => ({ account, kind: "silicon", custodian: { id: "c:bob" }, org: null, admin: false }),
  "/v1/balance": () => ({ view: "budget", spendable_cents: 2000, budget, pays_from: { name: "Bob" }, limits: {} }),
};

let browser, folder, server, site, tab;
let sent = []; // every change the page asked for: [method, path, body]
let refused = []; // every other address it tried
let now = answers;

before(async () => {
  folder = await mkdtemp(join(tmpdir(), "payments-money-"));
  process.env.SILICON_PAYMENTS_BACKEND_URL = BACKEND;
  const root = import.meta.dirname;
  await build({ root, logLevel: "error", build: { outDir: folder, emptyOutDir: true } });
  server = await preview({ root, logLevel: "error", build: { outDir: folder }, preview: { host: "127.0.0.1", port: 0, open: false } });
  site = `http://127.0.0.1:${server.httpServer.address().port}`;
  browser = await chromium.launch({ channel: "chrome" });
  tab = await browser.newPage({ reducedMotion: "reduce", viewport: { width: 1280, height: 1600 } });
  tab.setDefaultTimeout(10_000);
  await tab.route("**/*", route => {
    const request = route.request(), url = new URL(request.url());
    if (url.origin === site) return route.continue();
    if (url.origin !== BACKEND) return refused.push(url.href), route.abort();
    const headers = { "access-control-allow-origin": site, "access-control-allow-credentials": "true", "access-control-allow-headers": "content-type,idempotency-key", "access-control-allow-methods": "*" };
    if (request.method() === "OPTIONS") return route.fulfill({ status: 204, headers });
    if (request.method() === "GET") return route.fulfill({ headers, json: (now[url.pathname] ?? (() => ({ items: [] })))(url.searchParams) });
    sent.push([request.method(), url.pathname, request.postDataJSON()]);
    // Refused after it was written down: what a page does afterwards is not tested here.
    return route.fulfill({ status: 422, headers, json: { error: { code: "test", message: "Written down" } } });
  });
});
after(async () => {
  await browser?.close();
  server?.httpServer.closeAllConnections();
  await server?.close();
  if (folder) await rm(folder, { recursive: true, force: true });
});

const box = label => tab.getByRole("spinbutton", { name: label, exact: true });
const button = name => tab.getByRole("button", { name }).last();
const press = name => button(name).click();

/** Every place with an amount field: how to get there, what the button is called, and what a clear 10.50 sends. */
const places = [
  { what: "Add money", path: "/add-money", label: "Amount", action: /^Pay/, sends: ["POST", "/v1/topups", { cents: 1050 }] },
  { what: "Auto top-up", path: "/add-money", open: () => press("Change"), label: "Every month, add", action: "Save", sends: ["PUT", "/v1/auto-topup", { cents: 1050 }] },
  { what: "Budget: how much", path: "/budgets?for=si:bot", label: "How much", action: "Save", sends: ["PUT", "/v1/budgets/si%3Abot", { cents: 1050, max_payment_cents: 700, approval_above_cents: 700 }] },
  { what: "Budget: most per payment", path: "/budgets?for=si:bot", label: "Most per payment", action: "Save", sends: ["PUT", "/v1/budgets/si%3Abot", { cents: 2000, max_payment_cents: 1050, approval_above_cents: 700 }] },
  { what: "Budget: ask me above", path: "/budgets?for=si:bot", label: "Ask me above", action: "Save", sends: ["PUT", "/v1/budgets/si%3Abot", { cents: 2000, max_payment_cents: 700, approval_above_cents: 1050 }] },
  { what: "Limits for everyone: most per payment", path: "/budgets", open: () => press("Change"), label: "Most per payment", action: "Save", sends: ["PATCH", "/v1/limits", { max_payment_cents: 1050, approval_above_cents: 700 }] },
  { what: "Limits for everyone: ask me above", path: "/budgets", open: () => press("Change"), label: "Ask me above", action: "Save", sends: ["PATCH", "/v1/limits", { max_payment_cents: 700, approval_above_cents: 1050 }] },
  { what: "Answer a request with another amount", path: "/requests", open: () => press("Another Amount"), label: "How much", action: "Give Budget", sends: ["POST", "/v1/requests/r1/answer", { cents: 1050 }] },
  { what: "Give an app money", path: "/org", with: orgAdmin, open: async () => { await press("Give an App Money"); await tab.getByLabel("App id").fill("shop"); }, label: "How much", action: "Give Money", sends: ["POST", "/v1/org/app-funds", { cents: 1050 }] },
  { what: "Admin: reverse a payment", path: "/admin/payments", open: async () => { await press("Reverse"); await tab.getByLabel("Reason").fill("A mistake"); }, label: "Amount to reverse", action: "Reverse", sends: ["POST", "/v1/admin/payments/pay_1/reverse", { cents: 1050 }] },
  { what: "Checkout: add money and pay", path: "/checkout/chk_1", label: "Amount to add", action: /^Pay/, sends: ["POST", "/v1/topups", { cents: 1050 }] },
  { what: "Checkout with pretend money", path: "/checkout/chk_1", with: pretend, label: "Amount to add", action: /^Add .* and Pay$/, sends: ["POST", "/v1/topups", { cents: 1050, mode: "test" }] },
  { what: "Ask for money", path: "/", with: spender, open: () => press("Ask for More"), label: "How much", action: "Send Request", sends: ["POST", "/v1/requests", { cents: 1050 }] },
  { what: "Refund a sale", path: "/sell/shop/payments/pay_1", open: async () => { await press("Refund"); await tab.getByLabel("Reason").fill("Broken"); }, label: "Amount", action: "Refund", sends: ["POST", "/v1/apps/shop/payments/pay_1/refund", { cents: 1050 }] },
  { what: "Price of a new product", path: "/sell/shop/products/new", open: () => tab.getByLabel("Name", { exact: true }).fill("Poster"), label: "Price", action: "Create Product", sends: ["POST", "/v1/apps/shop/products", { cents: 1050 }] },
];
const place = what => places.find(p => p.what === what);

async function go(p, more = {}) {
  now = { ...answers, ...p.with, ...more };
  await tab.goto(site + p.path);
  await p.open?.();
  await box(p.label).waitFor();
  // Loaded, and nothing is on its way that a change of the page would answer.
  await tab.waitForLoadState("networkidle");
  sent = [];
}
const paste = (label, text) => box(label).evaluate((input, value) => {
  const data = new DataTransfer();
  data.setData("text", value);
  input.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
}, text);
/** Replaces what the field holds, as a person does. */
async function write(label, text, how = "type") {
  await box(label).click();
  await tab.keyboard.press("ControlOrMeta+A");
  if (how === "paste") return paste(label, text);
  await tab.keyboard.press("Backspace");
  await tab.keyboard.type(text);
}
/** A press of the mouse where the button is, also when it can't be pressed. */
async function pressAnyway(name) {
  await button(name).scrollIntoViewIfNeeded();
  const { x, y, width, height } = await button(name).boundingBox();
  await tab.mouse.click(x + width / 2, y + height / 2);
}
/** Time for a request that must not come. Longer than the wait before a price is asked for. */
const settle = () => tab.waitForTimeout(400);
const nothingSent = (why = "nothing is sent") => assert.deepEqual(sent, [], why);

async function sends(p, expected = p.sends) {
  await press(p.action);
  await assert.doesNotReject(async () => { for (let left = 50; !sent.length; left--) { if (!left) throw new Error("Nothing was sent"); await tab.waitForTimeout(50); } });
  const [method, path, body] = sent[0];
  assert.deepEqual([method, path], expected.slice(0, 2));
  assert.deepEqual(Object.fromEntries(Object.keys(expected[2]).map(key => [key, body[key]])), expected[2]);
  assert.equal(sent.length, 1);
}

for (const p of places) test(`${p.what}: an unclear amount is not sent, and a clear one is`, async () => {
  await go(p);
  for (const [text, how] of [["10,50", "type"], ["10.000", "paste"]]) {
    await write(p.label, text, how);
    await pressAnyway(p.action);
    await settle();
    nothingSent(`${how} ${text}, then the button`);
    assert.equal(await box(p.label).inputValue(), text);
    assert.ok(await tab.getByText(UNCLEAR).first().isVisible(), "the field says how to write it");
    await box(p.label).focus();
    await tab.keyboard.press("Enter");
    await settle();
    nothingSent(`${how} ${text}, then Enter`);
  }
  await write(p.label, "10.50");
  await sends(p);
  assert.equal(await box(p.label).inputValue(), "10.50");
  await tab.getByText(UNCLEAR).first().waitFor({ state: "detached" });
});

// ---- what is written, what is shown, what is sent

const asked = place("Ask for money");
const written = [
  // how, text, shown, cents (null: nothing can be sent)
  ["type", "10,50", "10,50", null],
  ["type", "10.50", "10.50", 1050],
  ["type", "1,050", "1,050.00", 105000],
  ["type", "1,050.00", "1,050.00", 105000],
  ["type", "10,", "10.00", 1000],
  ["type", "", "", null],
  ["paste", "10,50", "10.50", 1050], // two digits after the last separator: only one reading
  ["paste", "10.50", "10.50", 1050],
  ["paste", "1,050", "1,050.00", 105000],
  ["paste", "1,050.00", "1,050.00", 105000],
  ["paste", "10.000", "10.000", null],
  ["paste", "10,", "10.00", 1000],
];
for (const [how, text, shown, cents] of written) test(`${how} "${text}": shows "${shown}", sends ${cents ?? "nothing"}`, async () => {
  await go(asked);
  await write(asked.label, text, how);
  if (cents === null) {
    await pressAnyway(asked.action);
    await settle();
    nothingSent();
    assert.equal(await tab.getByText(UNCLEAR).count() > 0, text !== "");
  } else await sends(asked, ["POST", "/v1/requests", { cents }]);
  assert.equal(await box(asked.label).inputValue(), shown);
});

const edits = [
  ["a point and cents behind it", [".50"], "20.50", 2050],
  ["a comma and cents behind it", [",50"], "20,50", null],
  ["one more digit", ["5"], "205.00", 20500],
  ["the last digit replaced", ["Backspace", "5"], "25.00", 2500],
  ["the comma corrected", [",50", "ArrowLeft", "ArrowLeft", "Backspace", "."], "20.50", 2050],
];
for (const [what, steps, shown, cents] of edits) test(`an amount of 20.00 with ${what}: shows "${shown}", sends ${cents ?? "nothing"}`, async () => {
  await go(asked);
  assert.equal(await box(asked.label).inputValue(), "20.00");
  await box(asked.label).focus();
  await tab.keyboard.press("End");
  for (const step of steps) await (/^[A-Z]/.test(step) ? tab.keyboard.press(step) : tab.keyboard.type(step));
  if (cents === null) {
    await pressAnyway(asked.action);
    await settle();
    nothingSent();
  } else await sends(asked, ["POST", "/v1/requests", { cents }]);
  assert.equal(await box(asked.label).inputValue(), shown);
});

// ---- where an empty field means something

test("an emptied limit still means no limit", async () => {
  const p = place("Limits for everyone: most per payment");
  await go(p);
  await write(p.label, "");
  await sends(p, ["PATCH", "/v1/limits", { max_payment_cents: null, approval_above_cents: 700 }]);
});
test("an unclear limit that is folded away is not sent as no limit, and the form says where it is", async () => {
  const p = place("Budget: most per payment");
  await go(p);
  await write(p.label, "10,50");
  await press("More limits");
  await box(p.label).waitFor({ state: "hidden" });
  await pressAnyway(p.action);
  await settle();
  nothingSent();
  assert.ok(await tab.getByText("Open “More limits”: an amount there can be read in two ways.").isVisible());
});
for (const p of [place("Auto top-up"), place("Checkout: add money and pay"), place("Add money")]) test(`${p.what}: a new amount can't be sent under the price of the last one`, async () => {
  // The price of $50 never comes.
  let priced = 0;
  await go(p, { "/v1/quote": query => (priced++, query.get("cents") === "5000" ? {} : answers["/v1/quote"](query)) });
  await write(p.label, "50");
  await pressAnyway(p.action);
  await settle();
  nothingSent();
  assert.ok(priced, "a price was asked for");
});

test("no page tried a real server", () => assert.deepEqual(refused.filter(url => !url.startsWith("https://fonts.")), []));
