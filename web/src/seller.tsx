// The selling side: the apps someone may open, and for each what it sells, who paid, what it earned and what its server was told.
// Every link starts from `home`, never from the app id: the demo shop lives at /sell/demo, and its app id is "demo:<uuid>".
import { Fragment, useEffect, useMemo, useRef, useState, type ComponentProps, type FormEvent, type ReactNode } from "react";
import { BadgeCheck, CalendarClock, Check, ChevronDown, Clock, FlaskConical, Hash, KeyRound, Landmark, Link2, Package, PackageX, Repeat, Send, Trash2, Undo2, Webhook } from "lucide-react";
import { geoNaturalEarth1, geoPath } from "d3-geo";
import { feature } from "topojson-client";
import world from "world-atlas/countries-110m.json";
import { Alert } from "@teamofsilicons/silicon-ui/alert";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { CodeBlock } from "@teamofsilicons/silicon-ui/code-block";
import { ColorPicker } from "@teamofsilicons/silicon-ui/color-picker";
import { Combobox } from "@teamofsilicons/silicon-ui/combobox";
import { CopyButton } from "@teamofsilicons/silicon-ui/copy-button";
import { Dialog, DialogContent } from "@teamofsilicons/silicon-ui/dialog";
import { DonutChart } from "@teamofsilicons/silicon-ui/donut-chart";
import { EmptyState } from "@teamofsilicons/silicon-ui/empty-state";
import { Input } from "@teamofsilicons/silicon-ui/input";
import { JsonViewer } from "@teamofsilicons/silicon-ui/json-viewer";
import { LineChart } from "@teamofsilicons/silicon-ui/line-chart";
import { Progress } from "@teamofsilicons/silicon-ui/progress";
import SegmentedControl from "@teamofsilicons/silicon-ui/segmented-control";
import { Skeleton } from "@teamofsilicons/silicon-ui/skeleton";
import { Switch } from "@teamofsilicons/silicon-ui/switch";
import { Tabs, TabsList, TabsTrigger } from "@teamofsilicons/silicon-ui/tabs";
import { Textarea } from "@teamofsilicons/silicon-ui/textarea";
import "./seller.css";
import { api, cents, country, day, flag, navigate, paid as paidIn, percent, setMode, time, usd, usdShort, useLinks, useLoad, useMode, words, type Mode } from "./api";
import { AppLogo, CheckoutPreview, type Item, type Seller as Brand } from "./checkout";
import { byNumber, countries } from "./geo";
import { until } from "./home";
import { Activity, Ask, Bar, Box, Breakdown, CardHead, Dollars, Face, Facts, Hero, Loaded, Page as PlainPage, Problem, Row, Rows, Section, SeeAll, Stat, Stats, Status, Who, change, useAct } from "./ui";

const APPS = "silicon-payments:apps";
/** Apps opened before, for the sidebar. The demo shop has its own place, so it is never one of them. */
export const rememberedApps = (): string[] => (JSON.parse(localStorage.getItem(APPS) ?? "[]") as string[]).filter(app => !app.startsWith("demo:"));
const remember = (app: string, name: string) => {
  localStorage.setItem(APPS, JSON.stringify([app, ...rememberedApps().filter(a => a !== app)].slice(0, 8)));
  // Beside the list and not in it: browsers already hold it as bare ids.
  localStorage.setItem(`${APPS}:${app}`, name);
};

const KINDS: Record<string, string> = { one_time: "One time", subscription: "First subscription payment", renewal: "Renewal", carbon: "Carbons", silicon: "Silicons", org: "Orgs", org_fund: "Org fund" };
const SALES = [["payments", "Payments"], ["subscriptions", "Subscriptions"], ["customers", "Customers"], ["refunds", "Refunds"]];
const NOW = () => Date.now() / 1000;
const DAY = 86_400;
export const count = (n: number, one: string) => `${n.toLocaleString()} ${one}${n === 1 ? "" : "s"}`;
const every = (p: { cents: number; period?: string | null }) => `${usd(p.cents)}${p.period ? ` a ${p.period}` : ""}`;

/** What seller.css styles is inside this, so its short names never reach another page. */
const Page = ({ children, ...rest }: ComponentProps<typeof PlainPage>) => <PlainPage {...rest}><div className="selling">{children}</div></PlainPage>;

export function SellerApps() {
  const load = useLoad<{ items: { app_id: string; name: string; logo_url?: string | null }[] }>("/v1/apps");
  const [app, setApp] = useState("");
  const listed = load.data?.items ?? [];
  const apps = [...listed, ...rememberedApps().filter(id => !listed.some(a => a.app_id === id)).map(id => ({ app_id: id, name: localStorage.getItem(`${APPS}:${id}`) ?? id, logo_url: null }))];
  return (
    <Page title="Your Apps" actions={<ButtonLink href="/docs/add-payments-to-an-app" variant="secondary" size="sm">Read the Guide</ButtonLink>}>
      <Problem error={load.error} />
      <ul className="cards apps">
        <li>
          <a className="card" href="/sell/demo">
            <CardHead face={<span className="face lg"><FlaskConical size={18} aria-hidden="true" /></span>} name="Demo Shop" id="Pretend money" />
          </a>
        </li>
        {apps.map(a => (
          <li key={a.app_id}>
            <a className="card" href={`/sell/${encodeURIComponent(a.app_id)}`}>
              <CardHead face={<AppLogo seller={a} />} name={a.name} id={a.app_id} />
            </a>
          </li>
        ))}
        {load.loading && !load.data ? <li className="waiting"><Skeleton lines={4} label="Loading your apps" /></li> : null}
      </ul>
      <Section title="Another App" description="The list has the apps you published. Open a draft by its app id: only its authors can.">
        <form className="openApp" onSubmit={e => { e.preventDefault(); if (app.trim()) navigate(`/sell/${encodeURIComponent(app.trim())}`); }}>
          <Input label="App id" value={app} onChange={e => setApp(e.target.value)} placeholder="my-app" autoComplete="off" spellCheck={false} />
          <Button type="submit" variant="secondary" disabled={!app.trim()}>Open</Button>
        </form>
      </Section>
    </Page>
  );
}

type Props = { app: string; home: string; base: string; mode: Mode; demo: boolean; ready: boolean; seller: any; reload: () => void };

export function Seller({ app, home, tab, id }: { app: string; home: string; tab: string; id?: string }) {
  const demo = app.startsWith("demo:");
  const chosen = useMode();
  // A demo shop only has pretend money, whatever the switch says.
  const mode = demo ? "test" : chosen;
  const base = `/v1/apps/${encodeURIComponent(app)}`;
  const seller = useLoad<any>(`${base}/seller?mode=${mode}`);
  const [status, setStatus] = useState("all");
  const s = seller.data?.seller;
  useEffect(() => { if (s && !demo) remember(app, seller.data.branding.name); }, [s, app, demo]);
  // A paused seller still sees what it sold and earned; it only can't take new payments.
  const ready = demo || (["approved", "paused"].includes(s?.status) && !!s?.agreement_at);
  const closed = mode === "live" && !ready;
  const props: Props = { app, home, base, mode, demo, ready, seller: seller.data, reload: seller.reload };
  if (id && tab === "payments") return <Sale {...props} id={id} />;
  if (id && tab === "customers" && seller.data && !closed) return <Customer {...props} id={id} />;
  if (id && tab === "products" && seller.data && !closed) return id === "new" ? <NewProduct {...props} /> : <Product key={id} {...props} id={id} />;

  const tabs = [["overview", "Overview"], ["products", "Products"], ["payments", "Sales"], ["earnings", "Earnings"], ["webhooks", demo ? "Events" : "Webhook"], ["settings", demo ? "Checkout" : "Settings"]];
  const sales = SALES.some(([value]) => value === tab);
  return (
    <Page title={seller.data?.branding?.name ?? (demo ? "Demo Shop" : app)} parent={{ label: "Your Apps", href: "/sell" }} actions={demo ? <ButtonLink href="/demo" variant="secondary" size="sm">Buy Something</ButtonLink> : undefined}>
      {seller.error ? null : (
        <Tabs value={sales ? "payments" : tab} onValueChange={value => navigate(value === "overview" ? home : `${home}/${value}`)}>
          <TabsList aria-label="Pages of this app">{tabs.map(([value, label]) => <TabsTrigger key={value} value={value}>{label}</TabsTrigger>)}</TabsList>
        </Tabs>
      )}
      <Loaded load={seller} lines={8}>
        {() => (
          <>
            {s.status === "paused" ? <Alert tone="warning" title="Team of Silicons paused this app">It can’t take new payments. Write to payments@teamofsilicons.com to sort it out.</Alert> : null}
            {sales && !closed ? (
              // One place for all four lists: moved, it would drop the keyboard's focus on the way.
              <div className="which">
                <SegmentedControl label="Sales" size="sm" value={tab} onValueChange={value => navigate(`${home}/${value}`)} options={SALES.map(([value, label]) => ({ value, label }))} />
                {tab === "subscriptions" ? <SegmentedControl label="Status" size="xs" value={status} onValueChange={setStatus} options={[{ value: "all", label: "All" }, { value: "active", label: "Active" }, { value: "past_due", label: "Past due" }, { value: "cancelled", label: "Cancelled" }]} /> : null}
              </div>
            ) : null}
            {tab === "settings" ? <Settings {...props} />
              : closed ? <>{tab === "overview" ? <Setup {...props} /> : null}<Closed {...props} settings={tab !== "overview"} /></>
              : tab === "products" ? <Products {...props} />
              : tab === "payments" ? <Payments {...props} />
              : tab === "subscriptions" ? <Subscribers {...props} status={status} />
              : tab === "customers" ? <Customers {...props} />
              : tab === "refunds" ? <Refunds {...props} />
              : tab === "earnings" ? <Earnings {...props} />
              : tab === "webhooks" ? <Webhooks {...props} />
              : <Overview key={mode} {...props} />}
          </>
        )}
      </Loaded>
    </Page>
  );
}

/** Live was chosen, and this app can't take real money yet. */
function Closed({ home, seller, settings }: Props & { settings: boolean }) {
  const status = seller.seller.status;
  return (
    <EmptyState icon={<FlaskConical size={16} />} title="No real money yet"
      description={!settings ? "Everything works in test mode meanwhile." : status === "requested" ? "Team of Silicons is looking at your request." : status === "approved" ? "You are approved. Accept the seller agreement to start." : status === "declined" ? "Team of Silicons declined your request. Settings says why." : "Selling for real is invite only. Everything works in test mode meanwhile."}
      action={<><Button variant="primary" onClick={() => setMode("test")}>Switch to Test Mode</Button>{status === "requested" || !settings ? null : <ButtonLink variant="secondary" href={`${home}/settings`}>Open Settings</ButtonLink>}</>} />
  );
}

/** The first few of a long list, and the rest one press away. */
function Some<T>({ items, first, children }: { items: T[]; first: number; children: (items: T[]) => ReactNode }) {
  const [all, setAll] = useState(false);
  return (
    <>
      {children(all ? items : items.slice(0, first))}
      {items.length > first ? <Button className="showAll" variant="ghost" size="sm" onClick={() => setAll(!all)}>{all ? "Show Fewer" : `Show All ${items.length}`}</Button> : null}
    </>
  );
}
/** An amount over a quieter line about it. */
const Amount = ({ children, note }: { children: ReactNode; note?: ReactNode }) => <span className="stacked">{children}{note ? <span className="muted">{note}</span> : null}</span>;
const Copyable = ({ value, label }: { value: string; label: string }) => <div className="copy"><span className="mono">{value}</span><CopyButton value={value} label={label} iconOnly /></div>;

/** Opens a checkout with pretend money, to see and pay it as a buyer would. */
function useTest({ base, home, demo }: Props) {
  const { act, busy, error } = useAct();
  const [on, setOn] = useState("");
  const open = (p: any) => {
    setOn(p.id);
    // A live product does not exist in test mode, so its name and price are sent instead.
    const what = p.mode === "test" ? { product_id: p.id } : { name: p.name, description: p.description, cents: p.cents, kind: p.kind, period: p.period ?? undefined };
    const back = demo ? {} : { success_url: `${location.origin}${home}/${p.mode === "test" ? "payments" : `products/${p.id}`}`, cancel_url: `${location.origin}${home}/products` };
    void act(async () => { const { checkout } = await api<any>(`${base}/checkouts`, "POST", { mode: "test", ...what, ...back }); navigate(`/checkout/${checkout.id}`); });
  };
  return { open, busy, on: busy ? on : "", error };
}

// ---------------------------------------------------------------- overview

/** What is left to do before this app can sell. It is gone once everything is done. */
function Setup(props: Props) {
  const { base, home, mode, ready, seller } = props;
  // Products and the webhook are kept apart for test and live; what counts is the mode being looked at, once it can be used.
  const at = ready ? mode : "test";
  const products = useLoad<{ items: any[] }>(`${base}/products?mode=${at}`);
  const bought = useLoad<{ items: any[] }>(`${base}/payments?mode=test&limit=1`);
  const hook = useLoad<any>(`${base}/webhook?mode=${at}`);
  const bank = useLoad<any>(`${base}/payout-details`);
  const test = useTest(props);
  const failed = [products, bought, hook, bank].find(load => load.error)?.error;
  if (failed) return <Problem error={failed} />;
  if (!products.data || !bought.data || !hook.data || !bank.data) return null;
  const s = seller.seller, sold = products.data.items.find(p => p.active);
  // While live is closed to this app its steps are done in test mode, all but asking for approval.
  const link = (href: string, label: string) => <ButtonLink size="sm" variant="secondary" href={`${home}/${href}`} onClick={() => { if (href !== "settings" && at !== mode) setMode(at); }}>{label}</ButtonLink>;
  const steps: { title: string; detail: string; icon: ReactNode; done: boolean; end: ReactNode }[] = [
    { title: "Make a product", detail: "A name and a price", icon: <Package size={16} />, done: !!sold, end: link("products/new", "New Product") },
    { title: "Buy it with pretend money", detail: "See the checkout as your buyers will", icon: <FlaskConical size={16} />, done: !!bought.data.items.length, end: <Button size="sm" variant="secondary" loading={!!test.on} disabled={!sold} onClick={() => test.open(sold)}>Test Checkout</Button> },
    { title: "Set the webhook", detail: "How your server hears of a payment", icon: <Webhook size={16} />, done: !!hook.data.webhook, end: link("webhooks", "Set Webhook") },
    { title: "Get approved for real money", detail: s.status === "requested" ? "Team of Silicons is looking at your request" : s.status === "approved" ? "Approved. Accept the seller agreement to start" : s.status === "declined" ? `Declined: ${s.decline_reason}` : "Say what you will sell", icon: <BadgeCheck size={16} />, done: ready, end: s.status === "requested" ? <Status value="requested" label="Waiting" /> : link("settings", s.status === "approved" ? "Accept" : s.status === "declined" ? "Ask Again" : "Ask") },
    { title: "Add your bank details", detail: "Where your earnings are sent", icon: <Landmark size={16} />, done: !!bank.data.details, end: link("earnings", "Add Details") },
  ];
  const done = steps.filter(step => step.done).length;
  if (done === steps.length) return null;
  return (
    <Section title="Set Up" actions={<span className="muted">{done} of {steps.length} done</span>}>
      <Problem error={test.error} />
      <Bar value={done} max={steps.length} colour="var(--success)" label={`${done} of ${steps.length} steps done`} />
      <div className="setup"><Rows label="Steps">{steps.map(step => <Row key={step.title} tone={step.done ? "in" : ""} icon={step.done ? <Check size={16} /> : step.icon} title={<>{step.title}{step.done ? <span className="srOnly">, done</span> : null}</>} detail={step.done ? undefined : step.detail} end={step.done ? undefined : step.end} />)}</Rows></div>
    </Section>
  );
}

const shapes = (feature(world as any, (world as any).objects.countries) as any).features.filter((f: any) => f.id !== "010");
const draw = geoPath(geoNaturalEarth1().fitSize([960, 470], { type: "FeatureCollection", features: shapes } as any));
const land: { code?: string; d: string }[] = shapes.map((f: any) => ({ code: byNumber.get(String(f.id).padStart(3, "0")), d: draw(f) ?? "" }));

/** Where the money comes from: every country shaded by what it paid. */
function WorldMap({ rows }: { rows: any[] }) {
  const values = useMemo(() => new Map<string, any>(rows.map(r => [r.country, r])), [rows]);
  const most = Math.max(1, ...rows.map(r => r.gross_cents));
  const [over, setOver] = useState<string | null>(null);
  const shown = over ? values.get(over) : null;
  return (
    <figure className="map">
      <svg viewBox="0 0 960 470" role="img" aria-label={`Sales by country. ${rows.slice(0, 5).map(r => `${country(r.country)} ${usd(r.gross_cents)}`).join(", ")}.`}>
        {land.map((shape, index) => {
          const row = shape.code ? values.get(shape.code) : undefined;
          return <path key={index} d={shape.d} className={row ? "sold" : undefined} style={row ? { fillOpacity: 0.22 + 0.78 * Math.sqrt(row.gross_cents / most) } : undefined} onMouseEnter={() => setOver(shape.code ?? null)} onMouseLeave={() => setOver(null)} />;
        })}
      </svg>
      <figcaption className="muted center">{over ? `${flag(over)} ${country(over)}: ${shown ? `${usd(shown.gross_cents)} from ${count(shown.payments, "payment")}` : "no sales"}` : "Darker means more sales"}</figcaption>
    </figure>
  );
}

const DATE = new Intl.DateTimeFormat("en", { month: "short", day: "numeric", timeZone: "UTC" });
/** Every day of the period, the quiet ones too, which the answer leaves out. A long period goes a week at a time. */
function points(a: any) {
  const found = new Map<string, any>(a.by_day.map((d: any) => [d.day, d]));
  const midnight = (seconds: number) => Date.parse(new Date(seconds * 1000).toISOString().slice(0, 10));
  const known = a.by_day.map((d: any) => Date.parse(d.day));
  const last = Math.max(midnight(a.to), ...known), step = a.days > 90 ? 7 : 1;
  const all: { key: string; label: string; axisLabel: string; values: { gross: number; net: number } }[] = [];
  for (let at = Math.min(midnight(a.from), ...known), n = 0; at <= last; at += DAY * 1000, n++) {
    const key = new Date(at).toISOString().slice(0, 10), sold = found.get(key);
    if (n % step === 0) all.push({ key, label: step === 1 ? DATE.format(at) : `Week of ${DATE.format(at)}`, axisLabel: DATE.format(at), values: { gross: 0, net: 0 } });
    const values = all[all.length - 1].values;
    values.gross += (sold?.gross_cents ?? 0) / 100;
    values.net += (sold?.net_cents ?? 0) / 100;
  }
  return all;
}

function Overview(props: Props) {
  const { base, mode, home, demo } = props;
  const [days, setDays] = useState("30");
  const load = useLoad<any>(`${base}/analytics?mode=${mode}&days=${days}`);
  // The last numbers stay while another period loads, so the lines move instead of starting over.
  const kept = useRef<any>(undefined);
  if (load.data) kept.current = load.data;
  const a = load.error ? undefined : kept.current;
  const setup = demo ? null : <Setup {...props} />;
  if (!a) return <>{setup}<Loaded load={load} lines={10}>{() => null}</Loaded></>;
  const t = a.totals, p = a.previous, s = a.subscriptions, f = a.fee_tier, e = a.earnings;
  const ready = Math.max(0, e.available_cents);
  const fee = (
    <Section title="Your Fee" description="All that Team of Silicons takes. Nothing is due each month, and a refunded sale gets its fee back." actions={<SeeAll href="/docs/fees">How Fees Work</SeeAll>}>
      <Box className="form">
        <Facts items={[["Buyers in India", percent(f.india_bps)], ["Buyers elsewhere", percent(f.elsewhere_bps)], ...a.by_fee_rate.map((r: any): [string, ReactNode] => [`Taken at ${percent(r.fee_bps)}`, `${usd(r.fee_cents)} on ${count(r.payments, "payment")}`])]} />
        {f.reached ? null : <Progress value={f.sales_cents} max={f.threshold_cents} label={`${usd(f.sales_cents)} of ${usd(f.threshold_cents)} sold. After that, 4.5% and 7%`} />}
      </Box>
    </Section>
  );
  if (!t.payments && !p.payments && !e.pending_cents && !e.available_cents && !a.checkouts.opened && !f.sales_cents && days === "30")
    return <>{setup}<EmptyState title="No sales yet" description={demo ? "Buy something from your own shop, then come back." : "What you sell and earn shows here."} action={demo ? <ButtonLink href="/demo" variant="primary">Buy Something</ButtonLink> : undefined} />{fee}</>;
  return (
    <>
      {setup}
      <Section title={a.days === 365 ? "Last 12 Months" : `Last ${a.days} Days`} description="Days in the chart are UTC days." actions={<SegmentedControl className="fits" label="Period" size="sm" value={days} onValueChange={setDays} options={[{ value: "7", label: "7 days" }, { value: "30", label: "30 days" }, { value: "90", label: "90 days" }, { value: "365", label: "12 months" }]} />}>
        <div className="four"><Stats>
          <Stat label="Sales" value={usdShort(t.gross_cents)} moved={change(t.gross_cents, p.gross_cents)} hint="What buyers paid" />
          <Stat label="You earned" value={usdShort(t.net_cents)} moved={change(t.net_cents, p.net_cents)} hint="After fees and refunds" />
          <Stat label="On hold now" value={usdShort(e.pending_cents)} hint="Sold in the last 3 days" />
          <Stat label="Ready to pay out" value={usdShort(ready)} hint={<a href={`${home}/earnings`}>See earnings</a>} />
        </Stats></div>
        <Box>
          <LineChart label="Sales over time" emptyLabel="No sales in this period" height={220} loading={load.loading} formatValue={v => usd(v * 100)} formatTick={v => usdShort(v * 100).replace(/\.00$/, "")}
            series={[{ key: "gross", label: "Sales", area: true }, { key: "net", label: "After fees" }]} data={points(a)} />
        </Box>
        <div className="four"><Stats>
          <Stat label="Payments" value={t.payments} moved={change(t.payments, p.payments)} />
          <Stat label="Customers" value={t.customers} moved={p.customers ? change(t.customers, p.customers) : undefined} hint={`${t.new_customers} new`} />
          <Stat label="Average payment" value={usd(t.average_order_cents)} moved={change(t.average_order_cents, p.average_order_cents)} />
          <Stat label="Refunded" value={percent(a.refund_rate_bps)} hint={`${usd(t.refunded_cents)} in ${count(t.refunds, "refund")}`} />
        </Stats></div>
      </Section>
      {t.payments ? <From a={a} home={home} /> : null}
      <div className="two">
        <Section title="From Sales to Earnings"><Box><Breakdown lines={a.breakdown.map((line: any) => ({ ...line, label: ({ "Gross volume": "Sales", "Net volume": "You earned" } as Record<string, string>)[line.label] ?? line.label }))} /></Box></Section>
        {fee}
      </div>
      <Section title="Subscriptions" description="A yearly plan counts as a twelfth of its price each month. Subscriptions that are set to end are left out of the monthly number." see={`${home}/subscriptions`}>
        <div className="three"><Stats>
          <Stat label="Each month" value={usd(s.mrr_cents)} hint={`${usd(a.projected_arr_cents)} a year`} />
          <Stat label="Active" value={s.active} hint={`${s.by_silicons} held by Silicons`} />
          <Stat label="Past due" value={s.past_due} hint="End after 3 days unpaid" />
          <Stat label="New" value={s.new} hint={`${usd(s.new_mrr_cents)} a month`} />
          <Stat label="Ended" value={s.churned} hint={`${usd(s.churned_mrr_cents)} a month`} />
          <Stat label="Set to end" value={s.cancelling} hint="Still in a paid period" />
        </Stats></div>
      </Section>
      <Section title="Checkouts" see={`${home}/products`}>
        <div className="three few"><Stats>
          <Stat label="Paid" value={percent(a.checkout_conversion_bps)} hint={`${a.checkouts.paid} of ${a.checkouts.opened} opened`} />
          <Stat label="Still open" value={a.checkouts.still_open} />
          <Stat label="Expired unpaid" value={a.checkouts.expired} />
        </Stats></div>
      </Section>
    </>
  );
}

/** The period's sales, taken apart one way at a time. */
function From({ a, home }: { a: any; home: string }) {
  const [by, setBy] = useState("products");
  const gross = Math.max(1, a.totals.gross_cents);
  const share = (c: number) => percent(Math.round((c * 10_000) / gross));
  const whole = (v: number) => usdShort(Math.round(v) * 100).replace(/\.00$/, "");
  const donut = (label: string, rows: any[]) => <Box><DonutChart label={label} size={190} formatValue={whole} totalLabel="Sold" data={rows.map(r => ({ key: r.kind, label: KINDS[r.kind] ?? words(r.kind), value: r.gross_cents / 100 }))} /></Box>;
  return (
    <Section title="Where Sales Come From" actions={<SegmentedControl className="fits" label="Sales by" size="sm" value={by} onValueChange={setBy} options={[{ value: "products", label: "Products" }, { value: "countries", label: "Countries" }, { value: "buyers", label: "Buyers" }, { value: "customers", label: "Customers" }]} />}>
      {by === "products" ? (
        <Some items={a.by_product as any[]} first={6}>{items => <div className="ranked"><Rows>{items.map((r, i) => (
          <Row key={`${r.product_id ?? "none"}-${i}`} title={r.name} detail={<Bar value={r.gross_cents} max={a.by_product[0].gross_cents} colour="var(--series-1)" label={`${share(r.gross_cents)} of sales`} />} amount={<Amount note={`${count(r.payments, "payment")}, ${share(r.gross_cents)}`}>{usd(r.gross_cents)}</Amount>} />
        ))}</Rows></div>}</Some>
      ) : by === "countries" ? (
        <>
          <Box><WorldMap rows={a.by_country} /></Box>
          <Some items={a.by_country as any[]} first={6}>{items => <Rows>{items.map(r => (
            <Row key={r.country} icon={flag(r.country)} title={country(r.country)} detail={[count(r.customers, "customer"), count(r.payments, "payment"), `${share(r.gross_cents)} of sales`, `fee ${usd(r.fee_cents)}`].join(" · ")} amount={<Amount note={`You earn ${usd(r.net_cents)}`}>{usd(r.gross_cents)}</Amount>} />
          ))}</Rows>}</Some>
        </>
      ) : by === "buyers" ? <div className="two">{donut("Sales by kind of buyer", a.by_buyer_kind)}{donut("Sales by kind of payment", a.by_payment_kind)}</div>
      : <Rows>{a.top_customers.map((c: any) => <Row key={c.account} lead={<Face id={c.id} uuid={c.account} />} title={c.id ?? c.account} detail={`${flag(c.country)} ${country(c.country)} · ${count(c.payments, "payment")}`} amount={usd(c.spent_cents)} href={`${home}/customers/${c.account}`} />)}</Rows>}
    </Section>
  );
}

// ---------------------------------------------------------------- sales

const refunded = (p: any) => (p.refunded_cents >= p.cents ? "refunded" : p.refunded_cents ? "partly_refunded" : null);
const SaleRows = ({ items, home, buyer = true }: { items: any[]; home: string; buyer?: boolean }) => (
  <Some items={items} first={25}>{shown => <Rows>{shown.map(p => (
    <Row key={p.id} href={`${home}/payments/${p.id}`} lead={buyer ? <Face id={p.buyer_id} uuid={p.buyer} name={p.buyer_name} /> : undefined}
      title={<span className="withStatus">{p.description}{refunded(p) ? <Status value={refunded(p)} /> : null}</span>}
      detail={[buyer ? p.buyer_id : null, time(p.created_at), p.kind === "one_time" ? null : p.kind === "subscription" ? "Subscribed" : KINDS[p.kind] ?? words(p.kind), flag(p.country)].filter(Boolean).join(" · ")}
      amount={<Amount note={`You earn ${usd(p.net_cents)}`}>{usd(p.cents)}</Amount>} />
  ))}</Rows>}</Some>
);

function Payments({ base, mode, home, demo }: Props) {
  // shortcut: only the latest 200 of each list are shown, add paging once an app sells more than that in a sitting.
  const load = useLoad<{ items: any[] }>(`${base}/payments?mode=${mode}&limit=200`);
  return <Loaded load={load} lines={8}>{({ items }) => (items.length ? <SaleRows items={items} home={home} /> : (
    <EmptyState title="No payments yet" description="Try the checkout of one of your products." action={<ButtonLink href={demo ? "/demo" : `${home}/products`} variant="primary">{demo ? "Buy Something" : "Open Products"}</ButtonLink>} />
  ))}</Loaded>;
}

function Sale({ base, home, id }: Props & { id: string }) {
  const load = useLoad<any>(`${base}/payments/${encodeURIComponent(id)}`);
  const [refunding, setRefunding] = useState(false);
  const [dollars, setDollars] = useState<number | null>(null);
  const [reason, setReason] = useState("");
  const p = load.data?.payment;
  const left = p ? p.cents - p.refunded_cents : 0;
  const mono = (value: string | null) => (value ? <span className="mono">{value}</span> : null);
  return (
    <Page title={p?.description ?? "Payment"} parent={{ label: "Payments", href: `${home}/payments` }}>
      <Loaded load={load} lines={8}>
        {({ breakdown, activity, hold, refunds }) => (
          <>
            <Hero label={`${KINDS[p.kind] ?? words(p.kind)}, ${time(p.created_at)}`} cents={p.cents} note={<span className="withStatus"><Status value={refunded(p) ?? "paid"} />{p.mode === "test" ? <Status value="test" label="Test" /> : null}</span>}
              actions={left > 0 ? <Button variant="secondary" onClick={() => { setRefunding(true); setDollars(left / 100); setReason(""); }}>Refund</Button> : undefined} />
            <div className="two">
              <Section title="Where the Money Went" description={hold.note}>
                {/* What is left after refunds only says something once there is one. */}
                <Box><Breakdown lines={p.refunded_cents ? breakdown : breakdown.filter((line: any) => line.label !== "Net earnings")} /></Box>
                {left > 0 ? <Rows><Row icon={p.earnings_state === "pending" ? <Clock size={16} /> : <Check size={16} />} tone={p.earnings_state === "pending" ? "warning" : "in"} title={p.earnings_state === "pending" ? "On hold" : "Hold is over"} detail={p.earnings_state === "pending" ? `Ready to pay out ${until(hold.available_at)}, ${day(hold.available_at)}` : `Since ${day(hold.available_at)}`} href={`${home}/earnings`} /></Rows> : null}
              </Section>
              <Section title="Buyer">
                <Rows><Row lead={<Face id={p.buyer_id} uuid={p.buyer} name={p.buyer_name} />} title={p.buyer_name ?? p.buyer_id} detail={p.buyer_name ? p.buyer_id : words(p.buyer_kind)} href={`${home}/customers/${p.buyer}`} /></Rows>
                <Box><Facts items={[
                  ["Country", `${flag(p.country)} ${country(p.country)}`],
                  ["Payment", mono(p.id)], ["Checkout", mono(p.checkout_id)], ["Subscription", mono(p.subscription_id)],
                  ["Your notes", Object.keys(p.metadata ?? {}).length ? mono(JSON.stringify(p.metadata)) : null],
                ]} /></Box>
              </Section>
            </div>
            {refunds.length ? <Section title="Refunds"><Rows>{refunds.map((r: any) => <Row key={r.id} icon={<Undo2 size={16} />} title={r.reason} detail={time(r.created_at)} amount={<Amount note={`${usd(r.fee_cents)} of the fee came back`}>−{usd(r.cents)}</Amount>} />)}</Rows></Section> : null}
            <Section title="What Happened"><Activity nested items={activity.map((e: any, i: number) => ({ ...e, id: i, actor_label: e.by })).reverse()} empty={{ title: "Nothing yet", description: "Changes to this payment show here." }} /></Section>
            <Ask open={refunding} onClose={() => setRefunding(false)} title={`Refund ${p.description}?`} description="The buyer has it back in their Silicon Balance at once. It comes out of your earnings, and that share of the fee comes back to you." action="Refund" danger done="Refunded"
              disabled={!cents(dollars) || cents(dollars)! > left || !reason.trim()} onSubmit={() => api(`${base}/payments/${id}/refund`, "POST", { cents: cents(dollars), reason }).then(load.reload)}>
              <Dollars label="Amount" value={dollars} onChange={setDollars} quick={[]} description={`Up to ${usd(left)}`} error={(cents(dollars) ?? 0) > left ? `Only ${usd(left)} is left to refund.` : undefined} />
              <Textarea label="Reason" value={reason} onChange={e => setReason(e.target.value)} description="The buyer sees it." />
            </Ask>
          </>
        )}
      </Loaded>
    </Page>
  );
}

function Refunds({ base, mode, home }: Props) {
  const load = useLoad<{ items: any[] }>(`${base}/refunds?mode=${mode}&limit=200`);
  return <Loaded load={load} lines={8}>{({ items }) => (items.length ? <Some items={items} first={25}>{shown => <Rows>{shown.map(r => (
    <Row key={r.id} icon={<Undo2 size={16} />} href={`${home}/payments/${r.payment_id}`} title={r.description} detail={`${[r.buyer_id, time(r.created_at), `by ${r.by_kind === "seller" ? "you" : "Team of Silicons"}`].join(" · ")}${r.reason ? ` · “${r.reason}”` : ""}`} amount={<Amount note={`Fee back ${usd(r.fee_cents)}`}>−{usd(r.cents)}</Amount>} />
  ))}</Rows>}</Some> : <EmptyState title="No refunds yet" description="Refund a payment from its page." />)}</Loaded>;
}

function Customers({ base, mode, home }: Props) {
  const load = useLoad<{ items: any[] }>(`${base}/customers?mode=${mode}&limit=200`);
  return <Loaded load={load} lines={8}>{({ items }) => (items.length ? <Some items={items} first={25}>{shown => <Rows>{shown.map(c => (
    <Row key={c.account} href={`${home}/customers/${c.account}`} lead={<Face id={c.id} uuid={c.account} name={c.name} />} title={c.name ?? c.id}
      detail={[c.name ? c.id : null, country(c.country), c.subscriptions ? count(c.subscriptions, "subscription") : null, `last paid ${day(c.last_at)}`].filter(Boolean).join(" · ")}
      amount={<Amount note={count(c.payments, "payment")}>{usd(c.spent_cents)}</Amount>} />
  ))}</Rows>}</Some> : <EmptyState title="No customers yet" description="Everyone who pays shows here." />)}</Loaded>;
}

function Customer({ base, mode, home, id }: Props & { id: string }) {
  const load = useLoad<any>(`${base}/customers/${encodeURIComponent(id)}?mode=${mode}`);
  const who = load.data?.customer;
  return (
    <Page title={who?.name ?? who?.id ?? "Customer"} parent={{ label: "Customers", href: `${home}/customers` }}>
      <Loaded load={load} lines={8}>
        {c => (
          <>
            <Hero label="Spent" cents={c.payments.reduce((sum: number, p: any) => sum + p.cents - p.refunded_cents, 0)} note={<span className="withStatus"><Who id={who.id} name={who.name} uuid={who.account} /></span>}
              actions={<Status value={c.status} label={c.status === "none" ? "Never paid" : undefined} />} />
            {c.subscriptions.length ? <Section title="Subscriptions"><SubscriptionRows items={c.subscriptions.map((s: any) => ({ ...s, subscriber_id: who.id, subscriber_name: who.name }))} base={base} reload={load.reload} /></Section> : null}
            <Section title="Payments">{c.payments.length ? <SaleRows items={c.payments} home={home} buyer={false} /> : <EmptyState title="No payments yet" description={`Nothing paid in ${mode === "test" ? "test mode" : "live money"}.`} />}</Section>
          </>
        )}
      </Loaded>
    </Page>
  );
}

function SubscriptionRows({ items, base, reload }: { items: any[]; base: string; reload: () => void }) {
  const [ending, setEnding] = useState<any>(null);
  const [now, setNow] = useState(false);
  const [reason, setReason] = useState("");
  const [on, setOn] = useState("");
  const { act, busy, error } = useAct();
  const renew = (s: any, fail: boolean) => {
    setOn(`${s.id}${fail}`);
    void act(async () => {
      const { result } = await api<any>(`${base}/subscriptions/${s.id}/renew`, "POST", { fail });
      reload();
      if (!fail && result.status !== "renewed") throw new Error(`${s.name} could not be renewed. It is ${result.status === "cancelled" ? "cancelled" : "past due"} now.`);
    }, fail ? "The renewal failed, as asked" : "Renewed for another period");
  };
  const ends = (s: any) => s.cancel_at_period_end && s.status === "active";
  // What is ending already, or has no paid time left, can only end now.
  const onlyNow = (s: any) => !!s && (ends(s) || s.status === "past_due");
  const tests = (s: any) => s.mode === "test" && s.status !== "cancelled" && !ends(s);
  return (
    <>
      <Some items={items} first={25}>{shown => <Rows>{shown.map(s => (
        <Fragment key={s.id}>
          <Row wideEnd={tests(s)} lead={<Face id={s.subscriber_id} uuid={s.subscriber} name={s.subscriber_name} />}
            title={<span className="withStatus">{s.name}<Status value={ends(s) ? "cancelling" : s.status} label={ends(s) ? "Ending" : undefined} /></span>}
            detail={[s.subscriber_id ?? words(s.subscriber_kind), every(s), s.status === "cancelled" ? `ended ${day(s.cancelled_at)}` : s.status === "past_due" ? `was due ${day(s.period_end)}` : `${ends(s) ? "ends" : "renews"} ${day(s.period_end)}`, `since ${day(s.created_at)}`].join(" · ")}
            end={s.status === "cancelled" ? undefined : (
              <>
                {tests(s) ? <Button size="sm" variant="secondary" loading={busy && on === `${s.id}false`} disabled={busy} onClick={() => renew(s, false)}>Renew Now</Button> : null}
                {tests(s) && s.status === "active" ? <Button size="sm" variant="secondary" loading={busy && on === `${s.id}true`} disabled={busy} onClick={() => renew(s, true)}>Make It Fail</Button> : null}
                <Button size="sm" variant={tests(s) ? "ghost" : "secondary"} disabled={busy} onClick={() => { setEnding(s); setNow(onlyNow(s)); setReason(""); }}>{ends(s) ? "End Now" : "End"}</Button>
              </>
            )} />
          {/* Under the row it is about: a long list would leave it out of sight at the top. */}
          {error && on.startsWith(s.id) ? <li className="fault"><Problem error={error} /></li> : null}
        </Fragment>
      ))}</Rows>}</Some>
      <Ask open={!!ending} onClose={() => setEnding(null)} title={`End ${ending?.name ?? "this subscription"}?`} description={`For ${ending?.subscriber_id ?? "this subscriber"}. ${onlyNow(ending) ? "It ends right away. " : ""}Nothing is refunded by itself: refund the last payment if you want to.`} action="End Subscription" danger done={now ? "Subscription ended" : "It will not renew"}
        disabled={!reason.trim()} onSubmit={() => api(`${base}/subscriptions/${ending.id}/cancel`, "POST", { immediately: now, reason }).then(reload)}>
        {onlyNow(ending) ? null : <label className="between"><span className="rowBody"><span>End it now</span><span className="muted">Otherwise it ends on {day(ending?.period_end)}, when the paid time is over</span></span><Switch checked={now} onCheckedChange={setNow} aria-label="End it now" /></label>}
        <Textarea label="Reason" value={reason} onChange={e => setReason(e.target.value)} description="The subscriber sees it." />
      </Ask>
    </>
  );
}

function Subscribers({ base, mode, status }: Props & { status: string }) {
  const load = useLoad<{ items: any[] }>(`${base}/subscriptions?mode=${mode}&limit=200${status === "all" ? "" : `&status=${status}`}`);
  return <Loaded load={load} lines={8}>{({ items }) => (items.length ? <SubscriptionRows items={items} base={base} reload={load.reload} /> : <EmptyState icon={<Repeat size={16} />} title={status === "all" ? "No subscriptions yet" : `Nothing ${words(status).toLowerCase()}`} description={status === "all" ? "Sell something that is paid every month or year." : "No subscription is like that now."} />)}</Loaded>;
}

// ---------------------------------------------------------------- products and checkouts

function Products(props: Props) {
  const { base, mode, home } = props;
  const load = useLoad<{ items: any[] }>(`${base}/products?mode=${mode}`);
  const checkouts = useLoad<{ items: any[] }>(`${base}/checkouts?mode=${mode}&limit=30`);
  const test = useTest(props);
  return (
    <>
      <Section title="Products" description="A price never changes. To charge something else, make a new product and stop selling the old one." actions={<ButtonLink variant="primary" size="sm" href={`${home}/products/new`}>New Product</ButtonLink>}>
        <Problem error={test.error} />
        <Loaded load={load}>{({ items }) => (items.length ? <div className="goods"><Rows>{[...items].sort((a, b) => Number(b.active) - Number(a.active)).map(p => (
          <Row key={p.id} href={`${home}/products/${p.id}`} icon={p.period ? <Repeat size={16} /> : <Package size={16} />} title={p.name} detail={[every(p), p.description].filter(Boolean).join(" · ")}
            end={p.active ? <Button size="sm" variant="secondary" loading={test.on === p.id} disabled={test.busy} onClick={() => test.open(p)}>Test Checkout</Button> : <Status value="closed" label="Not for sale" />} />
        ))}</Rows></div> : <EmptyState icon={<Package size={16} />} title="No products yet" description="A name and a price, paid once or every month or year." />)}</Loaded>
      </Section>
      {checkouts.data && !checkouts.data.items.length ? null : (
        <Section title="Latest Checkouts" description="One is opened for each purchase. A checkout nobody pays expires after a day.">
          <Loaded load={checkouts}>{({ items }) => <Some items={items} first={5}>{shown => <Rows>{shown.map(c => (
            <Row key={c.id} title={c.name} detail={<>{time(c.created_at)} · <span className="mono">{c.id}</span></>} amount={<span className="withStatus end"><Status value={c.status} />{usd(c.cents)}</span>}
              href={c.payment_id ? `${home}/payments/${c.payment_id}` : c.status === "open" ? `/checkout/${c.id}` : undefined} />
          ))}</Rows>}</Some>}</Loaded>
        </Section>
      )}
    </>
  );
}

/** The real checkout, as it will look, beside whatever changes it. Its font loads the way the checkout loads it. */
function Preview({ seller, item }: { seller: Brand; item: Item }) {
  const family = seller.font_family;
  useEffect(() => {
    if (!family) return;
    // It waits for the typing to stop, so half a name is not asked for.
    const wait = setTimeout(() => {
      const link = (document.getElementById("preview-font") ?? document.head.appendChild(Object.assign(document.createElement("link"), { id: "preview-font", rel: "stylesheet" }))) as HTMLLinkElement;
      link.href = `https://fonts.googleapis.com/css2?family=${encodeURIComponent(family)}:wght@400;500;600&display=swap`;
    }, 600);
    return () => clearTimeout(wait);
  }, [family]);
  return <aside className="shown"><h2>What Buyers See</h2><CheckoutPreview seller={seller} item={item} /></aside>;
}

function NewProduct({ base, home, mode, seller }: Props) {
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [dollars, setDollars] = useState<number | null>(null);
  const [kind, setKind] = useState("one_time");
  const { act, busy, error } = useAct();
  const period = kind === "one_time" ? undefined : kind;
  const create = (event: FormEvent) => {
    event.preventDefault();
    void act(async () => {
      const { product } = await api<any>(`${base}/products`, "POST", { name: name.trim(), description: description.trim() || undefined, cents: cents(dollars), mode, ...(period ? { kind: "subscription", period } : {}) });
      navigate(`${home}/products/${product.id}`, true);
    }, "Product created");
  };
  return (
    <Page title="New Product" parent={{ label: "Products", href: `${home}/products` }}>
      <div className="beside">
        <form className="form" onSubmit={create}>
          <Input label="Name" value={name} onChange={e => setName(e.target.value)} autoFocus autoComplete="off" />
          <Input label="Description (optional)" value={description} onChange={e => setDescription(e.target.value)} autoComplete="off" />
          <Dollars label="Price" value={dollars} onChange={setDollars} quick={[]} description="It can’t be changed afterwards." />
          <SegmentedControl className="often" label="How often it is paid" value={kind} onValueChange={setKind} options={[{ value: "one_time", label: "Paid once" }, { value: "month", label: "Every month" }, { value: "year", label: "Every year" }]} />
          <Problem error={error} />
          <div className="formEnd"><ButtonLink href={`${home}/products`} variant="ghost">Cancel</ButtonLink><Button type="submit" variant="primary" loading={busy} disabled={!name.trim() || !cents(dollars)}>Create Product</Button></div>
        </form>
        <Preview seller={seller.branding} item={{ name: name.trim() || "Your product", description: description.trim(), cents: cents(dollars) ?? 0, period }} />
      </div>
    </Page>
  );
}

function Product(props: Props & { id: string }) {
  const { app, base, home, mode, demo, seller, id } = props;
  const load = useLoad<{ items: any[] }>(`${base}/products?mode=${mode}`);
  const p = load.data?.items.find(item => item.id === id);
  const test = useTest(props);
  const [made, setMade] = useState<any>(null);
  const { act, busy, error } = useAct();
  const { backend } = useLinks();
  const snippet = `curl -X POST "${backend}/v1/apps/${app}/checkouts" \\
  -H "Authorization: Proof $PROOF_TOKEN" \\
  -H "Idempotency-Key: order-1017" \\
  -H "Content-Type: application/json" \\
  -d '{
    "product_id": "${id}",
    "customer": "c:asha",
    "success_url": "https://your-app.example/thanks",
    "mode": "${mode}"
  }'`;
  return (
    <Page title={p?.name ?? "Product"} parent={{ label: "Products", href: `${home}/products` }}>
      <Loaded load={load} lines={8}>
        {() => !p ? <EmptyState icon={<Package size={16} />} title={`Not a ${mode} product`} description="Test and live products are kept apart." action={<ButtonLink href={`${home}/products`} variant="primary">All Products</ButtonLink>} /> : (
          <div className="beside">
            <div className="form">
              <Hero label={p.period ? `Every ${p.period}` : "One time"} cents={p.cents} note={p.description || undefined} actions={p.active ? <Button variant="primary" loading={!!test.on} onClick={() => test.open(p)}>Test Checkout</Button> : undefined} />
              <Problem error={test.error ?? error} />
              {demo || !p.active ? null : (
                <Section title="Sell It From Your App" description="Your server opens one checkout for each purchase, and sends the buyer to the url in the answer. The proof token comes from Silicon Accounts." actions={<SeeAll href="/docs/add-payments-to-an-app">Full Guide</SeeAll>}>
                  <CodeBlock code={snippet} filename="Open a checkout" language="bash" />
                </Section>
              )}
              <Rows>
                {demo || !p.active ? null : <Row icon={<Link2 size={16} />} title="Sell it by hand" detail="A link for one buyer, open for a day" end={<Button size="sm" variant="secondary" loading={busy} onClick={() => act(async () => setMade(await api(`${base}/checkouts`, "POST", { product_id: p.id, mode })))}>Make a Link</Button>} />}
                <Row icon={p.active ? <Package size={16} /> : <PackageX size={16} />} title={p.active ? "For sale" : "Not for sale"} detail={p.period ? (p.active ? "If you stop, running subscriptions keep renewing" : "Running subscriptions keep renewing") : undefined}
                  end={<Button size="sm" variant="secondary" loading={busy} onClick={() => act(() => api(`${base}/products/${p.id}`, "PATCH", { active: !p.active }).then(load.reload), p.active ? "No longer for sale" : "Selling again")}>{p.active ? "Stop Selling" : "Sell Again"}</Button>} />
                <Row icon={<Hash size={16} />} title="Product id" detail={<span className="mono">{p.id}</span>} end={<CopyButton value={p.id} label="Copy product id" iconOnly />} />
              </Rows>
            </div>
            <Preview seller={seller.branding} item={p} />
          </div>
        )}
      </Loaded>
      <Dialog open={!!made} onOpenChange={open => !open && setMade(null)}>
        <DialogContent title="Checkout link" description={made ? `For ${made.checkout.name}, ${usd(made.checkout.cents)}. Open until ${time(made.checkout.expires_at)}.` : undefined}>
          {made ? (
            <div className="form">
              <div className="linkFor"><span>For a Carbon</span><Copyable value={made.url} label="Copy link" /></div>
              <div className="linkFor"><span>For a Silicon, from its command line</span><Copyable value={made.for_silicons} label="Copy command" /></div>
            </div>
          ) : null}
        </DialogContent>
      </Dialog>
    </Page>
  );
}

// ---------------------------------------------------------------- earnings and payouts

function Earnings(props: Props) {
  const { base, mode, home, demo, seller } = props;
  const live = mode === "live";
  // shortcut: the hold is read from the latest 500 changes, have the server add it up once an app sells more than that in 3 days.
  const load = useLoad<any>(`${base}/earnings?mode=${mode}&limit=500`);
  const payouts = useLoad<{ items: any[] }>(live ? `${base}/payouts` : null);
  const details = useLoad<any>(demo ? null : `${base}/payout-details`);
  const [where, setWhere] = useState("IN");
  const [asking, setAsking] = useState(false);
  const [editing, setEditing] = useState(false);
  const [form, setForm] = useState({ legal_name: "", account_number: "", code: "", bank_name: "", tax: "" });
  const saved = details.data?.details;
  const quote = useLoad<any>(asking && (saved || where) ? `${base}/payouts/quote?country=${saved?.country ?? where}` : null);
  // A change of bank details holds payouts for 48 hours.
  const held = details.data?.changed_at && details.data.changed_at + 2 * DAY > NOW() ? details.data.changed_at + 2 * DAY : null;
  const field = (key: keyof typeof form, label: string, description?: string) => <Input label={label} value={form[key]} onChange={e => setForm({ ...form, [key]: e.target.value })} description={description} autoComplete="off" />;
  const body = () => ({ legal_name: form.legal_name, country: where, bank: { account_number: form.account_number, bank_name: form.bank_name, [where === "IN" ? "ifsc" : "swift"]: form.code }, tax: where === "IN" ? { pan: form.tax } : { tax_id: form.tax } });
  const complete = where && form.legal_name.trim() && form.account_number.trim() && form.code.trim() && (where !== "IN" || form.tax.trim());
  const fields = (
    <>
      <Combobox label="Country of the bank account" options={countries} value={where} onValueChange={setWhere} description={!where ? undefined : where === "IN" ? "Paid in rupees, free of charge." : "Paid as a US dollar wire. The bank’s fee is taken out of it."} />
      {field("legal_name", "Legal name", "The person or company the account belongs to.")}
      <div className="two">{field("account_number", "Account number")}{field("code", where === "IN" ? "IFSC" : "SWIFT code")}</div>
      <div className="two">{field("bank_name", "Bank name (optional)")}{field("tax", where === "IN" ? "PAN" : "Tax id (optional)")}</div>
    </>
  );
  return (
    <>
      {live && seller.seller.payouts_frozen ? <Alert tone="danger" title="Payouts are frozen">Team of Silicons has paused them. Your earnings are safe. Write to payments@teamofsilicons.com to sort it out.</Alert> : null}
      <Loaded load={load} lines={8}>
        {e => {
          const waiting = new Map<string, { at: number; cents: number; sales: number }>();
          for (const x of e.entries.filter((x: any) => x.available_at > NOW())) {
            const key = day(x.available_at), so = waiting.get(key) ?? { at: x.available_at, cents: 0, sales: 0 };
            waiting.set(key, { at: Math.max(so.at, x.available_at), cents: so.cents + x.cents, sales: so.sales + (x.kind === "sale" ? 1 : 0) });
          }
          return (
            <>
              <Hero label="Ready to pay out" cents={Math.max(0, e.available_cents)} note={!live ? "Pretend earnings are never paid out" : e.available_cents < 0 ? `Refunds took ${usd(-e.available_cents)} more than was ready. New earnings make up for it first` : e.available_cents < e.minimum_payout_cents ? `Payouts start at ${usd(e.minimum_payout_cents)}` : undefined}
                actions={live ? <Button variant="primary" disabled={!e.can_request_payout || !!held || seller.seller.payouts_frozen} onClick={() => setAsking(true)}>Ask for a Payout</Button> : undefined}
                facts={[live ? ["Paid out or on its way", usd(e.paid_out_cents)] : null]} />
              {waiting.size ? (
                <Section title="On Hold" description="New earnings wait 3 days before they can be paid out, so a refund can be taken out of them." actions={waiting.size > 1 ? <strong className="held">{usd(e.pending_cents)}</strong> : undefined}>
                  <Rows>{[...waiting].sort(([, a], [, b]) => a.at - b.at).map(([date, w]) => <Row key={date} icon={<CalendarClock size={16} />} title={`Ready ${until(w.at)}`} detail={`${date} · ${count(w.sales, "sale")}`} amount={usd(w.cents)} />)}</Rows>
                </Section>
              ) : null}
              {demo ? null : (
                <Section title="Paid To" description="Kept encrypted, and shown only to the admin who pays you.">
                  <Loaded load={details} lines={2}>{() => <Rows>
                    <Row icon={<Landmark size={16} />} tone={held ? "warning" : ""} title={saved ? saved.legal_name : "No bank account yet"} detail={saved ? `${[saved.bank?.bank_name, `account ${saved.bank?.account_number ?? ""}`, country(saved.country)].filter(Boolean).join(" · ")}${held ? `. Changed, so payouts wait until ${time(held)}` : ""}` : "Needed for your first payout"}
                      end={<Button size="sm" variant="secondary" onClick={() => setEditing(true)}>{saved ? "Change" : "Add Details"}</Button>} />
                  </Rows>}</Loaded>
                </Section>
              )}
              {live ? (
                <Section title="Payouts" description="Team of Silicons pays each one by hand. A declined payout goes back to what is ready.">
                  <Loaded load={payouts}>{({ items }) => (items.length ? <Rows>{items.map(p => (
                    <Row key={p.id} icon={<Landmark size={16} />} title={<span className="withStatus">{usd(p.cents)}<Status value={p.status} /></span>} detail={[`Asked ${day(p.created_at)}`, p.cost_cents && p.status !== "declined" ? `${usd(p.cost_cents)} to send` : null, p.bank_reference ? `reference ${p.bank_reference}` : null, p.reason].filter(Boolean).join(" · ")}
                      amount={p.paid_minor != null && p.status !== "declined" ? <Amount note={p.status === "paid" ? "You received" : "You receive"}>{paidIn(p.paid_minor, p.currency)}</Amount> : undefined} />
                  ))}</Rows> : <EmptyState icon={<Landmark size={16} />} title="No payouts yet" description={`Ask for one once ${usd(e.minimum_payout_cents)} is ready.`} />)}</Loaded>
                </Section>
              ) : null}
              <Section title="Sale by Sale" description="Each sale adds what is left after the fee. A refund takes it back out.">
                {e.entries.length ? <Some items={e.entries as any[]} first={8}>{shown => <Rows>{shown.map(x => (
                  <Row key={x.id} icon={x.kind === "refund" ? <Undo2 size={16} /> : x.kind === "sale" ? <Package size={16} /> : <Landmark size={16} />} title={x.description ?? words(x.kind)}
                    detail={[x.kind === "sale" ? null : words(x.kind), time(x.created_at), x.kind === "sale" && x.available_at > NOW() ? `ready ${until(x.available_at)}` : null].filter(Boolean).join(" · ")}
                    amount={<span className={x.cents < 0 ? undefined : "up"}>{x.cents < 0 ? "−" : "+"}{usd(Math.abs(x.cents))}</span>} href={x.payment_id ? `${home}/payments/${x.payment_id}` : undefined} />
                ))}</Rows>}</Some> : <EmptyState title="No earnings yet" description="They start with your first sale." />}
              </Section>
            </>
          );
        }}
      </Loaded>
      <Ask open={asking} onClose={() => setAsking(false)} title="Ask for a payout" description="Everything that is ready is paid out at once." action="Ask for a Payout" done="Payout requested" disabled={!quote.data?.can_request || (!saved && !complete)}
        onSubmit={() => api(`${base}/payouts`, "POST", { ...(saved ? {} : body()), confirm_cost_cents: quote.data.cost_cents }).then(() => { load.reload(); payouts.reload(); details.reload(); })}>
        {saved ? <Facts items={[["Paid to", saved.legal_name], ["Account", `${saved.bank?.account_number ?? ""}, ${country(saved.country)}`]]} /> : fields}
        <Loaded load={quote} lines={3}>{q => <Box>
          <Breakdown lines={[{ label: "Ready to pay out", cents: q.available_cents }, { label: "Cost to send", cents: 0 - q.cost_cents }, { label: "Sent", cents: q.available_cents - q.cost_cents, total: true }]} />
          <Facts items={[["You receive", <strong>{q.you_receive}</strong>]]} />
          {q.cost_cents ? <p className="muted">{q.cost_note}</p> : null}
        </Box>}</Loaded>
      </Ask>
      <Ask open={editing} onClose={() => setEditing(false)} title={saved ? "Change bank details" : "Add bank details"} description={saved ? "Payouts then wait for 48 hours, and every author of the app is told, so nobody can quietly redirect your money." : "Kept encrypted, and shown only to the admin who pays you."} action="Save Details" done="Details saved" disabled={!complete}
        onSubmit={() => api(`${base}/payout-details`, "PUT", body()).then(details.reload)}>
        {fields}
      </Ask>
    </>
  );
}

// ---------------------------------------------------------------- webhook

/** What an event says, in words, and about which product. */
function told(e: any): [string, string | undefined] {
  const data = e.body?.data ?? {};
  const about = data.payment?.description ?? data.name;
  const name: Record<string, string> = {
    "payment.paid": "Someone paid", "payment.refunded": "A payment was refunded", "subscription.created": "Someone subscribed", "subscription.renewed": "A subscription renewed", "subscription.past_due": "A renewal failed",
    // It is sent twice: once when the cancel is asked for, and again when the paid time is over.
    "subscription.cancelled": data.status === "active" ? "A subscription will end" : "A subscription ended", ping: "An example",
  };
  return [name[e.type] ?? e.type, about ? `${about}, ${usd(data.refund?.cents ?? data.payment?.cents ?? data.cents)}` : undefined];
}

function Delivery({ e, demo, base, reload }: { e: any; demo: boolean; base: string; reload: () => void }) {
  const [open, setOpen] = useState(false);
  const { act, busy, error } = useAct();
  const [name, about] = told(e);
  return (
    <li className="linked">
      <details className="delivery" onToggle={event => setOpen(event.currentTarget.open)}>
        <summary className="rowLink">
          <span className="rowBody"><span className="rowTitle">{name}</span><span className="rowDetail">{[about, time(e.created_at)].filter(Boolean).join(" · ")}</span></span>
          {demo ? null : <Status value={e.status === "pending" && e.attempts ? "retrying" : e.status} label={e.status === "pending" && !e.attempts ? "On its way" : undefined} />}
          <ChevronDown className="chevron" size={16} aria-hidden="true" />
        </summary>
        {open ? (
          <div className="deliveryBody">
            {demo ? null : (
              <div className="between">
                <span className="soft">{e.attempts ? [count(e.attempts, "try").replace("trys", "tries"), e.last_status ? `your server answered ${e.last_status}` : null, e.last_error].filter(Boolean).join(" · ") : "Not tried yet"}</span>
                <Button size="sm" variant="secondary" loading={busy} onClick={() => act(() => api(`${base}/deliveries/${e.id}/replay`, "POST").then(reload), "On its way again")}>Replay</Button>
              </div>
            )}
            <Problem error={error} />
            <JsonViewer data={e.body} rootName="event" label={e.type} defaultExpandDepth={3} searchable={false} showPath={false} />
          </div>
        ) : null}
      </details>
    </li>
  );
}

function Webhooks({ base, mode, demo }: Props) {
  const hook = useLoad<any>(demo ? null : `${base}/webhook?mode=${mode}`);
  const sent = useLoad<{ items: any[] }>(`${base}/deliveries?mode=${mode}&limit=100`);
  const [url, setUrl] = useState("");
  const [secret, setSecret] = useState<string | null>(null);
  const [asking, setAsking] = useState<"secret" | "remove" | null>(null);
  const { act, busy, error } = useAct();
  const at = hook.data?.webhook?.url as string | undefined;
  useEffect(() => setUrl(at ?? ""), [at]);
  useEffect(() => setSecret(null), [mode]);
  const save = async (to: string, rotate: boolean) => { const made = await api<any>(`${base}/webhook`, "PUT", { url: to, mode, rotate }); hook.reload(); return made.secret as string | null; };
  // Something is on its way, so the list looks again until it has arrived.
  const soon = !!at && !!sent.data?.items.some(e => e.status === "pending" && e.next_at < NOW() + 60);
  useEffect(() => {
    if (!soon) return;
    const again = setTimeout(sent.reload, 4000);
    return () => clearTimeout(again);
  }, [soon, sent.data, sent.reload]);
  return (
    <>
      {demo ? null : (
        <Section title={mode === "test" ? "Test Webhook" : "Webhook"} description="Silicon Payments calls this address when something happens. Each call is signed, tried again until your server answers, and safe to get twice. Test and live have one each." actions={<SeeAll href="/docs/webhooks">Full Guide</SeeAll>}>
          <Problem error={error} />
          <Loaded load={hook}>
            {h => (
              <>
                <form className="openApp wide" onSubmit={e => { e.preventDefault(); void act(async () => { const made = await save(url.trim(), !at); if (made) setSecret(made); }, "Webhook saved"); }}>
                  <Input label="Address" type="url" value={url} onChange={e => setUrl(e.target.value)} placeholder="https://your-app.example/webhooks/payments" autoComplete="off" spellCheck={false} />
                  <Button type="submit" variant="primary" loading={busy} disabled={!url.trim() || url.trim() === at}>Save</Button>
                </form>
                {secret ? <><Alert tone="success" title="Your signing secret, shown only now">Keep it on your server, and check every call with it.</Alert><Copyable value={secret} label="Copy secret" /></> : null}
                {at ? (
                  <Rows>
                    <Row icon={<Send size={16} />} title="Try it" detail="Your server gets a signed message" end={<Button size="sm" variant="secondary" disabled={busy} onClick={() => act(() => api(`${base}/webhook/test?mode=${mode}`, "POST").then(sent.reload), "Example on its way")}>Send an Example</Button>} />
                    <Row icon={<KeyRound size={16} />} title="Signing secret" detail="Shown once, when it is made" end={<Button size="sm" variant="secondary" onClick={() => setAsking("secret")}>New Secret</Button>} />
                    <Row icon={<Trash2 size={16} />} title="Stop telling this address" end={<Button size="sm" variant="secondary" onClick={() => setAsking("remove")}>Remove</Button>} />
                  </Rows>
                ) : null}
                <details className="fold"><summary>Events and signature<ChevronDown className="chevron" size={16} aria-hidden="true" /></summary><Facts items={[["Events", <span className="mono">{h.events.join(", ")}</span>], ["Signature", <span className="mono">{h.signature}</span>]]} /></details>
              </>
            )}
          </Loaded>
        </Section>
      )}
      <Section title={demo ? "What the App Was Told" : "What Was Sent"} description={demo ? "A real app gets these on its webhook, signed, seconds after each thing happens. The demo shop has no server, so they are kept here." : "A call your server does not answer with success is tried again, with longer waits each time. A replay keeps its event id."}>
        <Loaded load={sent} lines={8}>{({ items }) => (items.length ? <Some items={items} first={12}>{shown => <Rows>{shown.map(e => <Delivery key={e.id} e={e} demo={demo} base={base} reload={sent.reload} />)}</Rows>}</Some>
          : <EmptyState icon={<Webhook size={16} />} title="Nothing sent yet" description={demo ? "Buy something and see what the app hears." : at ? "Send an example to see one." : "It starts once there is an address."} action={demo ? <ButtonLink href="/demo" variant="primary">Buy Something</ButtonLink> : undefined} />)}</Loaded>
      </Section>
      <Ask open={!!asking} onClose={() => setAsking(null)} title={asking === "remove" ? "Remove this webhook?" : "Make a new secret?"} description={asking === "remove" ? "Your server stops hearing about payments, and the secret is gone." : "The old one stops working at once. Update your server right after."} action={asking === "remove" ? "Remove" : "Make New Secret"} danger done={asking === "remove" ? "Webhook removed" : "New secret made"}
        onSubmit={async () => { if (asking === "remove") { await api(`${base}/webhook?mode=${mode}`, "DELETE"); setSecret(null); hook.reload(); } else setSecret(await save(at!, true)); }} />
    </>
  );
}

// ---------------------------------------------------------------- settings

const COLOURS: [string, string, string][] = [["primary", "Button", "#171717"], ["primary_foreground", "Button text", "#FFFFFF"], ["background", "Left side", "#FAFAFA"], ["surface", "Right side", "#FFFFFF"], ["foreground", "Text", "#171717"], ["muted", "Quiet text", "#6B6B6B"], ["border", "Lines", "#E5E5E5"]];

function Settings(props: Props) {
  return <>{props.demo ? null : <RealMoney {...props} />}<Style {...props} /></>;
}

function RealMoney({ base, seller, ready, reload }: Props) {
  const s = seller.seller;
  const [sells, setSells] = useState(s.sells ?? "");
  const { act, busy, error } = useAct();
  return (
    <Section title="Real Money" description="Selling for real is invite only for now. Test mode works for every app from the start.">
      <Problem error={error} />
      {s.status === "declined" ? <Alert tone="danger" title="Team of Silicons declined this request">{s.decline_reason}</Alert> : null}
      {ready ? <Rows><Row icon={<BadgeCheck size={16} />} tone="in" title={s.status === "paused" ? "Approved, and paused for now" : "This app takes real money"} detail={`Seller agreement accepted ${day(s.agreement_at)}`} /></Rows>
        : s.status === "requested" ? <Rows><Row icon={<Clock size={16} />} tone="warning" title="Team of Silicons is looking at your request" detail={`“${s.sells}” · asked ${day(s.requested_at)}`} /></Rows>
        : s.status === "approved" || s.status === "paused" ? (
          <Box className="form">
            <p>You are approved. The seller agreement lets Team of Silicons sell this app: it is the seller on every receipt, keeps its fee, and pays you your earnings. <a href="/docs/why-it-works-this-way">Why it works this way</a></p>
            <div className="formEnd"><Button variant="primary" loading={busy} onClick={() => act(() => api(`${base}/seller/agreement`, "POST", { accept: true }).then(reload), "Agreement accepted")}>Accept the Seller Agreement</Button></div>
          </Box>
        ) : (
          <Box className="form">
            <Textarea label="What will you sell?" value={sells} onChange={e => setSells(e.target.value)} description="A sentence or two: what buyers get, and what it costs." />
            <div className="formEnd"><Button variant="primary" loading={busy} disabled={sells.trim().length < 10} onClick={() => act(() => api(`${base}/seller/request`, "POST", { sells }).then(reload), "Request sent")}>Ask to Take Real Money</Button></div>
          </Box>
        )}
    </Section>
  );
}

function Style({ base, seller, ready, reload }: Props) {
  const s = seller.seller, b = seller.branding, own = s.checkout ?? {};
  const [style, setStyle] = useState({ name: own.name ?? "", logo_url: own.logo_url ?? "", text: own.text ?? "", button: own.button ?? "", font_family: own.font_family ?? "" });
  const [colors, setColors] = useState<Record<string, string>>(own.colors ?? {});
  const products = useLoad<{ items: any[] }>(`${base}/products?mode=test`);
  const { act, busy, error } = useAct();
  // What Silicon Accounts gives: it comes back where nothing is chosen here.
  // shortcut: an API without `given` can't say what is under a change made here; drop this second answer once it is released.
  const given = b.given ? { ...b.given, colors: b.given.colors ?? {} } : { logo_url: own.logo_url ? null : b.logo_url, font_family: own.font_family ? null : b.font_family, colors: own.colors ? {} : b.colors ?? {} };
  const text = (key: keyof typeof style, label: string, more: object = {}) => <Input label={label} value={style[key]} onChange={e => setStyle({ ...style, [key]: e.target.value })} autoComplete="off" {...more} />;
  const save = (event: FormEvent) => {
    event.preventDefault();
    void act(() => api(`${base}/seller/checkout-style`, "PUT", { ...Object.fromEntries(Object.entries(style).filter(([, v]) => v)), ...(Object.keys(colors).length ? { colors: { ...given.colors, ...colors } } : {}) }).then(reload), "Checkout saved");
  };
  const first = products.data?.items.find(p => p.active);
  return (
    <Section title="Your Checkout" description="It starts with the name, logo, colours and font your app has in Silicon Accounts. Two lines always stay: Sold by Team of Silicons, and Paid with your Silicon Balance.">
      <div className="beside">
        <form className="form" onSubmit={save}>
          {text("name", "Name", { placeholder: s.name })}
          {text("logo_url", "Logo address", { type: "url", placeholder: "https://", description: "A square picture works best." })}
          {text("text", "Line under the product", { placeholder: "What happens after paying" })}
          {text("button", "Button", { placeholder: first?.period ? "Subscribe" : "Pay" })}
          {text("font_family", "Font", { placeholder: given.font_family ?? "Geist", description: "Any name from Google Fonts." })}
          <fieldset className="colours">
            <legend>Colours{Object.keys(colors).length ? <Button size="xs" variant="ghost" onClick={() => setColors({})}>Reset</Button> : null}</legend>
            {COLOURS.map(([key, label, plain]) => <ColorPicker key={key} label={label} value={colors[key] ?? given.colors[key] ?? plain} onValueChange={hex => setColors(now => ({ ...now, [key]: hex.slice(0, 7).toUpperCase() }))} />)}
          </fieldset>
          <Problem error={error} />
          <div className="formEnd"><Button type="submit" variant={ready || s.status === "requested" ? "primary" : "secondary"} loading={busy}>Save Checkout</Button></div>
        </form>
        <Preview item={first ?? { name: "Your product", description: "What it is", cents: 1_000 }}
          seller={{ ...b, name: style.name || s.name, logo_url: style.logo_url || given.logo_url, text: style.text, button: style.button, font_family: style.font_family || given.font_family, colors: { ...given.colors, ...colors } }} />
      </div>
    </Section>
  );
}
