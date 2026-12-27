// For Team of Silicons admins: what waits for a decision, the money, and every list, with the powers to put things right.
// Every change asks for a reason, which is kept in the history with who did it.
import { Fragment, useState, type ComponentProps, type ReactNode } from "react";
import { ArrowUpRight, Banknote, Bot, Check, CircleAlert, History as HistoryIcon, Inbox, Landmark, Percent, Plus, Repeat, Scale, ShieldCheck, Store, TrendingDown, Undo2 } from "lucide-react";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { Input } from "@teamofsilicons/silicon-ui/input";
import { Skeleton } from "@teamofsilicons/silicon-ui/skeleton";
import { Textarea } from "@teamofsilicons/silicon-ui/textarea";
import "./admin.css";
import { api, cents, country, day, flag, paid as paidIn, percent, time, usd, useLoad, useMode, words } from "./api";
import { count } from "./seller";
import { Activity, Ask, Bar, Dollars, Facts, Hero, Loaded, Page, Problem, Row, Rows, Section, Stat, Stats, Status, Table as PlainTable, Who, useAct, type Column } from "./ui";

/** Every list, in the two columns the first page shows them in: the money, then who and what it is about. */
const LISTS: Record<string, [title: string, icon: ReactNode]>[] = [
  {
    payouts: ["Payouts", <Banknote size={16} />],
    topups: ["Top-ups", <Plus size={16} />],
    payments: ["Payments", <ArrowUpRight size={16} />],
    refunds: ["Refunds", <Undo2 size={16} />],
    balances: ["Balances", <Landmark size={16} />],
    reconciliations: ["Daily Checks", <Scale size={16} />],
  },
  {
    sellers: ["Sellers", <Store size={16} />],
    subscriptions: ["Subscriptions", <Repeat size={16} />],
    budgets: ["Budgets", <Bot size={16} />],
    requests: ["Requests", <Inbox size={16} />],
    history: ["History", <HistoryIcon size={16} />],
    "admin-actions": ["Admin Actions", <ShieldCheck size={16} />],
  },
];
const TITLES: Record<string, string> = Object.fromEntries(LISTS.flatMap(Object.entries).map(([key, [title]]) => [key, title]));

/** One thing an admin can do: its button, and what the dialog behind it asks and says. */
type Doing = { label: string; title: string; path: string; description?: string; amount?: string; reference?: boolean; danger?: boolean; facts?: [string, ReactNode][] };
/** Opens that dialog. `reload` brings the page it was asked from up to date, in place. */
type Start = (doing: Doing, reload: () => void) => void;
/** Everyone has a demo shop, with an id that is long and tells an admin nothing. */
const appId = (id: string) => (id.startsWith("demo:") ? "demo shop" : id);
/** The status a request was answered with, in the words its custodian saw. */
const ANSWERS: Record<string, string> = { buy: "Bought for them", approve: "Approved", give: "Given as budget", decline: "Declined" };
/** A table that still says what each number is on a phone, where a row folds into a card and the headings are gone. */
const Table = ({ columns, ...rest }: ComponentProps<typeof PlainTable<any>>) => (
  <div className="adminTable">
    <PlainTable {...rest} columns={columns.map(c => ({ ...c, numeric: c.numeric ?? false, render: (row: any) => <><span className="cellName">{c.label}</span><span className="cell">{c.render ? c.render(row) : row[c.key]}</span></> }))} />
  </div>
);
/** Keyed by place, so the keyboard stays on the button when Freeze becomes Unfreeze. */
const Acts = ({ of, start }: { of: Doing[]; start: (doing: Doing) => void }) => <>{of.map((doing, i) => <Button key={i} size="sm" variant="secondary" aria-label={doing.title} onClick={() => start(doing)}>{doing.label}</Button>)}</>;

// What can be done to a seller and to a payout, the same from the first page and from their lists.
const sellerDecisions = (s: any): Doing[] => [
  ...(["requested", "declined"].includes(s.status) ? [{ label: "Approve", title: `Approve ${s.name}`, path: `/v1/admin/sellers/${s.app_id}/approve`, description: "It can take real money once an author accepts the seller agreement." }] : []),
  ...(s.status === "requested" ? [{ label: "Decline", title: `Decline ${s.name}`, path: `/v1/admin/sellers/${s.app_id}/decline`, description: "Every author is told, with this reason.", danger: true }] : []),
];
const sellerPowers = (s: any): Doing[] => [
  ...(s.status === "approved" ? [{ label: "Pause", title: `Pause ${s.name}`, path: `/v1/admin/sellers/${s.app_id}/pause`, description: "No new checkouts. Its sales, refunds and earnings stay visible to it.", danger: true }] : []),
  ...(s.status === "paused" ? [{ label: "Resume", title: `Resume ${s.name}`, path: `/v1/admin/sellers/${s.app_id}/resume` }] : []),
  s.payouts_frozen
    ? { label: "Unfreeze Payouts", title: `Unfreeze payouts to ${s.name}`, path: `/v1/admin/sellers/${s.app_id}/unfreeze-payouts` }
    : { label: "Freeze Payouts", title: `Freeze payouts to ${s.name}`, path: `/v1/admin/sellers/${s.app_id}/freeze-payouts`, danger: true },
];
const toSend = (p: any) => (p.paid_minor != null ? paidIn(p.paid_minor, p.currency) : usd(p.cents - p.cost_cents));
/** Where the money goes, as it has to be typed into the bank. */
const payTo = ({ details: d }: any): [string, ReactNode][] => [
  ["To", d?.legal_name],
  ["Country", country(d?.country)],
  ["Bank", d?.bank?.bank_name],
  ["Account", d?.bank?.account_number],
  [d?.bank?.ifsc ? "IFSC" : "SWIFT", d?.bank?.ifsc ?? d?.bank?.swift],
  [d?.tax?.pan ? "PAN" : "Tax ID", d?.tax?.pan ?? d?.tax?.tax_id],
];
const payoutDecisions = (p: any): Doing[] => [
  ...(p.status === "requested" ? [{ label: "Approve", title: `Approve ${toSend(p)} to ${p.details?.legal_name ?? p.app_id}`, path: `/v1/admin/payouts/${p.id}/approve` }] : []),
  ...(["requested", "approved"].includes(p.status) ? [
    { label: "Mark Paid", title: `Mark paid: ${toSend(p)} to ${p.details?.legal_name ?? p.app_id}`, path: `/v1/admin/payouts/${p.id}/pay`, description: "Send it by hand from the bank first. The seller is told.", reference: true,
      facts: [["By", p.method === "wire" ? "Wire, in US dollars" : "Bank transfer, in rupees"], ["Cost, already taken out", p.cost_cents ? `${usd(p.cost_cents)}: a $25 wire and its $15 certificate` : "Nothing"], ...payTo(p)] as [string, ReactNode][] },
    { label: "Decline", title: `Decline ${toSend(p)} to ${p.details?.legal_name ?? p.app_id}`, path: `/v1/admin/payouts/${p.id}/decline`, description: "The earnings go back to available. The seller is told why.", danger: true },
  ] : []),
];

export function Admin({ tab }: { tab: string }) {
  const [doing, setDoing] = useState<(Doing & { reload: () => void }) | null>(null);
  const [reason, setReason] = useState("");
  const [dollars, setDollars] = useState<number | null>(null);
  const [reference, setReference] = useState("");
  const start: Start = (next, reload) => { setDoing({ ...next, reload }); setReason(""); setDollars(null); setReference(""); };
  const submit = async () => {
    // Up to date after a refusal too: another admin may have been quicker, or only part of a balance was sent.
    const answer = await api(doing!.path, "POST", { reason, ...(cents(dollars) ? { cents: cents(dollars) } : {}), ...(reference ? { bank_reference: reference } : {}) }).finally(doing!.reload);
    if (answer.not_sent_cents) throw new Error(`${usd(answer.not_sent_cents)} was not sent back, because it was not added through a payment method. The rest was.`);
  };
  return (
    <>
      {tab === "overview" ? <Overview start={start} /> : tab === "economics" ? <Economics /> : <List key={tab} what={tab} start={start} />}
      <Ask open={!!doing} onClose={() => setDoing(null)} title={doing?.title ?? ""} description={doing?.description} action={doing?.label ?? ""} danger={doing?.danger} done="Done"
        disabled={reason.trim().length < 3 || (doing?.reference && !reference.trim()) || (dollars !== null && !cents(dollars))} onSubmit={submit}>
        {doing?.facts ? <Facts items={doing.facts} /> : null}
        {doing?.amount ? <Dollars label={doing.amount} value={dollars} onChange={setDollars} quick={[]} description="Leave empty for all of it." error={dollars === 0 ? "Type more than $0, or leave it empty." : undefined} /> : null}
        {doing?.reference ? <Input label="Bank reference" value={reference} onChange={e => setReference(e.target.value)} description="The UTR or wire reference of the transfer you made." /> : null}
        <Textarea label="Reason" value={reason} onChange={e => setReason(e.target.value)} description="Kept in the history with your name." />
      </Ask>
    </>
  );
}

function Overview({ start }: { start: Start }) {
  const load = useLoad<any>("/v1/admin/overview");
  return (
    <Page title="Admin">
      <Loaded load={load} lines={8}>
        {({ totals: t, feed, last_reconciliation: newest, last_whole_day: whole }) => (
          <>
            <Decisions totals={t} checks={checksOf(newest, whole)} start={start} reload={load.reload} />
            <Section title="Money" description="Real money only. The lists show test mode when the switch at the foot of the sidebar is on Test.">
              <div className="fourAcross">
                <Stats>
                  <Stat label="Held for customers" value={usd(t.balances_cents + t.set_aside_cents + t.app_funds_cents)} hint={`${usd(t.set_aside_cents)} set aside, ${usd(t.app_funds_cents)} with apps`} />
                  <Stat label="Owed to sellers" value={usd(t.earnings_owed_cents)} />
                  <Stat label="Sold" value={usd(t.sales_cents)} hint={count(t.payments, "payment")} />
                  <Stat label="Fees kept" value={usd(t.fees_cents)} hint={`Razorpay cost ${usd(t.gateway_cost_cents)}`} />
                  <Stat label="Added" value={usd(t.topups_cents)} hint={count(t.topups, "top-up")} />
                  <Stat label="Subscriptions" value={t.active_subscriptions} hint={`${t.past_due_subscriptions} past due`} />
                  <Stat label="Open requests" value={t.open_requests} />
                  <Stat label="Frozen balances" value={t.frozen_balances} />
                </Stats>
              </div>
            </Section>
            <DailyCheck checks={checksOf(newest, whole)} reload={load.reload} />
            <Section title="Lists">
              <div className="two">
                {LISTS.map((lists, i) => <Rows key={i} label={i ? "People and changes" : "Money"}>{Object.entries(lists).map(([key, [title, icon]]) => <Row key={key} icon={icon} title={title} href={`/admin/${key}`} />)}</Rows>)}
              </div>
            </Section>
            <Section title="Latest" see="/admin/history" description="Every top-up, payment, renewal, refund, budget change, request and payout. Nothing in it is ever changed or deleted.">
              {/* Without `ref`: a top-up's and a payment's own page only opens for whoever they belong to. */}
              <Activity nested items={feed.slice(0, 12).map((e: any) => ({ ...e, ref: null }))} empty={{ title: "Nothing yet", description: "Everything that happens shows here." }} />
            </Section>
          </>
        )}
      </Loaded>
    </Page>
  );
}

/** What waits for Team of Silicons, each with its answer beside it. */
function Decisions({ totals: t, checks, start, reload }: { totals: any; checks: any[]; start: Start; reload: () => void }) {
  // shortcut: a payout older than the newest 300 is not found here; ask the server for the waiting ones when there are that many.
  const sellers = useLoad<{ items: any[] }>(t.sellers_waiting ? "/v1/admin/list/sellers?limit=300" : null);
  const payouts = useLoad<{ items: any[] }>(t.payouts_waiting ? "/v1/admin/list/payouts?limit=300" : null);
  const loading = (load: typeof sellers) => load.loading && !load.data;
  const error = sellers.error ?? payouts.error;
  const asking = sellers.data?.items.filter(s => s.status === "requested") ?? [];
  const unsent = payouts.data?.items.filter(p => ["requested", "approved"].includes(p.status)) ?? [];
  const wrong = checks.filter(check => !check.ok);
  const nothing = !asking.length && !unsent.length && !wrong.length;
  const ask = (doing: Doing) => start(doing, () => [reload, sellers.reload, payouts.reload].forEach(again => again()));
  return (
    <Section title="Needs a Decision">
      <Problem error={error} />
      {loading(sellers) || loading(payouts) ? <Skeleton lines={2} label="Loading" /> : nothing && error ? null : (
        <Rows>
          {nothing ? <Row icon={<Check size={16} />} tone="in" title="Nothing is waiting" /> : null}
          {wrong.map(check => <Row key={check.id} icon={<CircleAlert size={16} />} tone="danger" title={unmatched(check.report.problems.length)} detail={checkedDay(check)} href="/admin/reconciliations" />)}
          {unsent.map(p => (
            <Row key={p.id} wideEnd icon={<Banknote size={16} />} title={`Send ${toSend(p)} to ${p.details?.legal_name ?? p.app_id}`}
              detail={`${p.app_id} earned ${usd(p.cents)} · ${p.status === "approved" ? "Approved, not sent yet" : `Asked on ${day(p.created_at)}`}`} end={<Acts of={payoutDecisions(p)} start={ask} />} />
          ))}
          {asking.map(s => (
            <Row key={s.app_id} wideEnd icon={<Store size={16} />} title={`${s.name} asks to sell`} detail={`${s.sells ? `“${s.sells}” · ` : ""}${s.app_id} · ${day(s.requested_at)}`} end={<Acts of={sellerDecisions(s)} start={ask} />} />
          ))}
        </Rows>
      )}
    </Section>
  );
}

/** 2026-12-23, the day a check was for, written like every other date. */
const dayOf = (date: string) => day(Date.parse(`${date}T12:00`) / 1000);
const unmatched = (n: number) => (n === 1 ? "1 thing does not match Razorpay" : `${n} things do not match Razorpay`);
/** What a check found: the problem, the money, then the ids to look it up by. */
const said = ({ problem, amount, currency, off_by_cents: off, ...ids }: any) => [problem, amount && paidIn(amount, currency), off && usd(off), ...Object.values(ids)].filter(Boolean).join(" · ");

/** The last day that was checked as a whole, and after it the day that still goes on, if somebody pressed Check Now. */
const checksOf = (newest: any, whole: any): any[] => [whole, newest && !newest.whole_day && !(newest.day <= whole?.day) ? newest : null].filter(Boolean);
/** A day that still went on was only checked up to a moment, and must never look like a whole one. */
const checkedDay = (check: any) => (check.whole_day ? dayOf(check.day) : `${dayOf(check.day)}, only until ${time(check.report.began_at ?? check.created_at)}`);

function DailyCheck({ checks, reload }: { checks: any[]; reload: () => void }) {
  const { act, busy, error } = useAct();
  const books: any = checks.at(-1)?.report.books;
  const now = <Button size="sm" variant="secondary" loading={busy} onClick={() => act(() => api("/v1/admin/reconcile", "POST").then(reload), "Checked")}>Check Now</Button>;
  return (
    <Section title="Daily Check" see={checks.some(check => check.report.problems.length > 5) ? "/admin/reconciliations" : undefined}
      description="When a day is over (UTC), each payment captured at Razorpay is checked against our top-ups, and our books against themselves. Check Now looks only at today so far.">
      <Problem error={error} />
      <Rows>
        {checks.length ? null : <Row icon={<Scale size={16} />} title="Not checked yet" end={now} />}
        {checks.map((check, i) => (
          <Fragment key={check.id}>
            <Row icon={check.ok ? <Scale size={16} /> : <CircleAlert size={16} />} tone={!check.ok ? "danger" : check.whole_day ? "in" : ""}
              title={!check.ok ? unmatched(check.report.problems.length) : check.whole_day ? "Everything matches Razorpay" : "Nothing wrong so far"}
              detail={`${checkedDay(check)} · ${count(check.report.matched, "payment")} matched, ${check.report.fixed} fixed${check.report.late ? `, ${check.report.late} from the days before` : ""}`} end={i ? undefined : now} />
            {check.report.problems.length ? <li><ul className="problems">{check.report.problems.slice(0, 5).map((problem: any, n: number) => <li key={n}>{said(problem)}</li>)}</ul></li> : null}
          </Fragment>
        ))}
        {books ? <li><dl className="heroFacts">{[["Added", books.added], ["Sent back", books.sent_back], ["Balances", books.balances], ["Set aside", books.set_aside], ["With apps", books.app_funds], ["Spent", books.spent]].map(([name, amount]) => <div key={name}><dt>{name}</dt><dd>{usd(amount)}</dd></div>)}</dl></li> : null}
      </Rows>
    </Section>
  );
}

const historyColumns: Column<any>[] = [
  { key: "at", label: "When", render: e => time(e.at), width: 140 },
  { key: "kind", label: "Kind", render: e => words(e.kind) },
  { key: "summary", label: "What happened", render: e => <span className="wrap">{e.summary}{e.reason ? <div className="muted">Reason: {e.reason}</div> : null}</span> },
  { key: "actor_label", label: "By", render: e => <span className="row tight">{e.actor_label === "system" ? "Automatic" : <Who id={e.actor_label} />}{e.admin ? <Status value="info" label="Admin" /> : null}</span> },
  { key: "cents", label: "Amount", numeric: true, render: e => (e.cents ? usd(e.cents) : null) },
];

/** What a transaction really costs and what we take, for every way money comes in and every kind of buyer. */
function Economics() {
  const mode = useMode();
  const load = useLoad<any>(`/v1/admin/economics?mode=${mode}`);
  const rupees = (paise: number | null) => (paise == null ? "" : paidIn(paise, "INR"));
  return (
    <Page wide title="Unit Economics">
      <Loaded load={load} lines={8}>
        {({ totals: t, money_in, sales, margin_cents, margin_cents_if_gst_claimed, notes }) => {
          const most = Math.max(t.fee_kept_cents, t.gateway_cost_cents, t.fx_loss_cents);
          const part = (icon: ReactNode, tone: "in" | "danger", title: string, amount: number, detail: string) => (
            <Row icon={icon} tone={tone} title={title} detail={<><span>{detail}</span><Bar value={amount} max={most} colour={`var(--${tone === "in" ? "success" : "danger"})`} label={usd(amount)} /></>} amount={tone === "danger" && amount ? `−${usd(amount)}` : usd(amount)} />
          );
          return (
            <>
              <Hero label={margin_cents < 0 ? "Loss so far" : "Profit so far"} cents={Math.abs(margin_cents)} note={margin_cents_if_gst_claimed === margin_cents ? null : `${usd(margin_cents_if_gst_claimed)} if the GST on Razorpay’s fees is claimed`} />
              <Section title="Where It Comes From" description={<ul className="notes">{notes.map((n: string) => <li key={n}>{n}</li>)}</ul>}>
                <div className="marginParts">
                  <Rows>
                    {part(<Percent size={16} />, "in", "Fees kept", t.fee_kept_cents, `${percent(Math.round((t.fee_kept_cents * 10000) / Math.max(1, t.sold_cents)))} of what was sold`)}
                    {part(<Landmark size={16} />, "danger", "Razorpay cost", t.gateway_cost_cents, `${percent(Math.round((t.gateway_cost_cents * 10000) / Math.max(1, t.credited_cents)))} of money added, ${usd(t.gateway_gst_cents)} of it GST`)}
                    {part(<TrendingDown size={16} />, "danger", "Exchange rate loss", t.fx_loss_cents, "Razorpay’s rate against the day’s rate")}
                  </Rows>
                </div>
              </Section>
              <div className="fourAcross">
                <Stats>
                  <Stat label="Money added" value={usd(t.credited_cents)} />
                  <Stat label="Not spent yet" value={usd(t.unspent_cents)} />
                  <Stat label="Sold, less refunds" value={usd(t.sold_cents)} />
                  <Stat label="Refunded" value={usd(t.refunded_cents)} />
                </Stats>
              </div>
              <Section title="Money Coming In" description="Razorpay charges when money is added, on everything the buyer pays, including their GST. Cost is measured against the dollars credited.">
                <Table caption="Top-ups by how they were paid" rows={money_in.map((r: any, i: number) => ({ ...r, id: String(i) }))} empty={{ title: "No money added yet", description: "Rows show once a top-up is paid." }} columns={[
                  { key: "country", label: "From", render: (r: any) => `${flag(r.country)} ${country(r.country)}` },
                  { key: "method", label: "Paid with", render: (r: any) => <span>{words(r.method)}{r.card ? ` ${r.card}` : ""}{r.international ? <Status value="info" label="International" /> : null}</span> },
                  { key: "currency", label: "In" },
                  { key: "topups", label: "Top-ups", numeric: true },
                  { key: "credited_cents", label: "Credited", numeric: true, render: (r: any) => usd(r.credited_cents) },
                  { key: "paid_minor", label: "Buyer paid", numeric: true, render: (r: any) => <span>{paidIn(r.paid_minor, r.currency)}{r.buyer_gst_minor ? <div className="muted">GST {paidIn(r.buyer_gst_minor, r.currency)}</div> : null}</span> },
                  { key: "gateway_fee_paise", label: "Razorpay took", numeric: true, render: (r: any) => <span>{rupees(r.gateway_fee_paise)}{r.gateway_gst_paise ? <div className="muted">GST {rupees(r.gateway_gst_paise)}</div> : null}</span> },
                  { key: "cost_cents", label: "Cost", numeric: true, render: (r: any) => <span>{usd(r.cost_cents)}<div className="muted">{percent(r.cost_bps)}{r.cost_bps_without_gst != null ? `, ${percent(r.cost_bps_without_gst)} without GST` : ""}</div></span> },
                  { key: "fx_loss_cents", label: "Rate loss", numeric: true, render: (r: any) => usd(r.fx_loss_cents) },
                  { key: "all_in_cost_bps", label: "All in", numeric: true, render: (r: any) => <strong>{percent(r.all_in_cost_bps)}</strong> },
                ]} />
              </Section>
              <Section title="Money Being Spent" description="The fee is kept only when money is spent on a sale. India: 2.5% until an app's first $2,000, then 4.5%. Elsewhere: 5%, then 7%.">
                <Table caption="Sales by kind of buyer" rows={sales.map((r: any, i: number) => ({ ...r, id: String(i) }))} empty={{ title: "No sales yet", description: "Rows show once something is bought." }} columns={[
                  { key: "region", label: "Buyer in" },
                  { key: "fee_bps", label: "Fee rate", render: (r: any) => percent(r.fee_bps) },
                  { key: "buyer_kind", label: "Buyer", render: (r: any) => words(r.buyer_kind) },
                  { key: "kind", label: "Kind", render: (r: any) => words(r.kind) },
                  { key: "payments", label: "Payments", numeric: true },
                  { key: "sold_cents", label: "Sold", numeric: true, render: (r: any) => usd(r.sold_cents) },
                  { key: "refunded_cents", label: "Refunded", numeric: true, render: (r: any) => usd(r.refunded_cents) },
                  { key: "fee_cents", label: "Fee charged", numeric: true, render: (r: any) => usd(r.fee_cents) },
                  { key: "fee_returned_cents", label: "Fee returned", numeric: true, render: (r: any) => usd(r.fee_returned_cents) },
                  { key: "fee_kept_cents", label: "Fee kept", numeric: true, render: (r: any) => <strong>{usd(r.fee_kept_cents)}</strong> },
                  { key: "seller_gets_cents", label: "Seller gets", numeric: true, render: (r: any) => usd(r.seller_gets_cents) },
                ]} />
              </Section>
            </>
          );
        }}
      </Loaded>
    </Page>
  );
}

/**
 * The newest of one kind of thing, with what can be done to each. Live or test, as the rest of the site; what is not
 * about one balance, such as a seller, a payout or a daily check, has no mode and shows in both.
 */
function List({ what, start }: { what: string; start: Start }) {
  const mode = useMode();
  // shortcut: live and test share these 300; ask the server for one mode when test ones crowd out the live ones.
  const load = useLoad<{ items: any[] }>(`/v1/admin/list/${what}?limit=300`);
  const acts = (...of: Doing[]) => <span className="row tight end"><Acts of={of} start={doing => start(doing, load.reload)} /></span>;
  const columns: Record<string, Column<any>[]> = {
    sellers: [
      { key: "app_id", label: "App", render: s => <span className="wrap"><strong>{s.name}</strong> <span className="mono">{s.app_id}</span><div className="muted">{s.sells}</div></span> },
      { key: "status", label: "Status", render: s => <span className="row tight"><Status value={s.status} label={s.status === "none" ? "Not asked yet" : undefined} />{s.agreement_at ? <Status value="ok" label="Agreed" /> : null}{s.payouts_frozen ? <Status value="frozen" label="Payouts frozen" /> : null}</span> },
      { key: "sales_cents", label: "Sold", numeric: true, render: s => usd(s.sales_cents) },
      { key: "earnings_cents", label: "Owed", numeric: true, render: s => usd(s.earnings_cents) },
      { key: "requested_at", label: "Asked", render: s => day(s.requested_at) },
      { key: "actions", label: "", render: s => acts(...sellerDecisions(s), ...sellerPowers(s)) },
    ],
    payouts: [
      { key: "created_at", label: "Asked", render: p => day(p.created_at) },
      { key: "app_id", label: "App", render: p => <span className="mono">{p.app_id}</span> },
      { key: "cents", label: "Earnings", numeric: true, render: p => <span>{usd(p.cents)}<div className="muted">cost {usd(p.cost_cents)}</div></span> },
      { key: "paid_minor", label: "To send", numeric: true, render: p => <strong>{p.paid_minor != null ? paidIn(p.paid_minor, p.currency) : ""}</strong> },
      { key: "details", label: "Pay to", render: p => <span>{p.details?.legal_name} ({p.details?.country})<div className="mono">{p.details?.bank?.bank_name} {p.details?.bank?.account_number} {p.details?.bank?.ifsc ?? p.details?.bank?.swift}</div><div className="muted">{p.details?.tax?.pan ? `PAN ${p.details.tax.pan}` : p.details?.tax?.tax_id ?? ""}</div></span> },
      { key: "status", label: "Status", render: p => <span className="row tight"><Status value={p.status} />{p.bank_reference ? <span className="mono">{p.bank_reference}</span> : null}</span> },
      { key: "actions", label: "", render: p => acts(...payoutDecisions(p)) },
    ],
    topups: [
      { key: "created_at", label: "When", render: t => time(t.created_at) },
      { key: "by", label: "By", render: t => <span className="row tight">{flag(t.country)}<Who id={t.by} /></span> },
      { key: "cents", label: "Credited", numeric: true, render: t => usd(t.cents) },
      { key: "paid_minor", label: "Paid", numeric: true, render: t => <span>{paidIn(t.paid_minor, t.currency)}{t.tax_minor ? <div className="muted">tax {paidIn(t.tax_minor, t.currency)}</div> : null}</span> },
      { key: "method", label: "With", render: t => <span>{words(t.method)} {t.card_network ?? ""} {t.card_type ?? ""}{t.international ? " (international)" : ""}<div className="muted">{words(t.purpose)}{t.mandate ? `, ${words(t.mandate)} approval` : ""}</div></span> },
      { key: "cost_cents", label: "Cost", numeric: true, render: t => (t.cost_cents != null ? <span>{usd(t.cost_cents)}<div className="muted">{t.fx_loss_cents ? `rate loss ${usd(t.fx_loss_cents)}` : ""}</div></span> : null) },
      { key: "status", label: "Status", render: t => <span className="row tight"><Status value={t.status} />{t.refunded_cents ? <span className="muted">{usd(t.refunded_cents)} sent back</span> : null}{t.failure ? <span className="muted">{t.failure}</span> : null}</span> },
    ],
    payments: [
      { key: "created_at", label: "When", render: p => time(p.created_at) },
      { key: "description", label: "Sale", render: p => <span><strong>{p.description}</strong><div className="mono">{appId(p.app_id)}</div></span> },
      { key: "buyer_id", label: "Buyer", render: p => <span className="row tight">{flag(p.country)}<Who id={p.buyer_id} /></span> },
      { key: "cents", label: "Paid", numeric: true, render: p => <span>{usd(p.cents)}{p.refunded_cents ? <div className="muted">{usd(p.refunded_cents)} refunded</div> : null}</span> },
      { key: "fee_cents", label: "Fee", numeric: true, render: p => <span>{usd(p.fee_cents - p.fee_refunded_cents)}<div className="muted">{percent(p.fee_bps)}</div></span> },
      { key: "kind", label: "Kind", render: p => words(p.kind) },
      { key: "actions", label: "", render: p => (p.refunded_cents < p.cents ? acts({ label: "Reverse", title: `Reverse ${p.description} for ${p.buyer_id}, ${usd(p.cents - p.refunded_cents)}`, path: `/v1/admin/payments/${p.id}/reverse`, description: "The buyer gets it back, it comes out of the seller's earnings, and the seller gets its fee back.", amount: "Amount to reverse", danger: true }) : null) },
    ],
    subscriptions: [
      { key: "created_at", label: "Since", render: s => day(s.created_at) },
      { key: "name", label: "Plan", render: s => <span><strong>{s.name}</strong><div className="mono">{appId(s.app_id)}</div></span> },
      { key: "subscriber_id", label: "Subscriber", render: s => <Who id={s.subscriber_id} /> },
      { key: "cents", label: "Price", render: s => `${usd(s.cents)} every ${s.period}` },
      { key: "status", label: "Status", render: s => <span className="row tight"><Status value={s.status} />{s.cancel_at_period_end ? <span className="muted">ends {day(s.period_end)}</span> : null}</span> },
      { key: "actions", label: "", render: s => acts({ label: "Refund", title: `Refund ${s.name} for ${s.subscriber_id}`, path: `/v1/admin/subscriptions/${s.id}/refund`, description: "Refunds its latest payment and ends it now.", danger: true }) },
    ],
    refunds: [
      { key: "created_at", label: "When", render: r => time(r.created_at) },
      { key: "payment_id", label: "Payment", render: r => <span className="wrap"><strong>{r.description}</strong><div className="mono">{r.payment_id}</div><div className="mono">{appId(r.app_id)}</div></span> },
      { key: "buyer_id", label: "Buyer", render: r => (r.buyer_id ? <Who id={r.buyer_id} /> : null) },
      { key: "reason", label: "Reason", render: r => <span className="wrap">{r.reason}</span> },
      { key: "by", label: "By", render: r => words(r.by_kind) },
      { key: "cents", label: "Refunded", numeric: true, render: r => usd(r.cents) },
      { key: "fee_cents", label: "Fee returned", numeric: true, render: r => usd(r.fee_cents) },
    ],
    requests: [
      { key: "created_at", label: "Asked", render: r => time(r.created_at) },
      { key: "silicon_id", label: "By", render: r => <Who id={r.silicon_id} /> },
      { key: "kind", label: "For", render: r => `${words(r.kind)}, ${usd(r.cents)}` },
      { key: "note", label: "Note", render: r => <span className="wrap">{r.note}</span> },
      { key: "status", label: "Status", render: r => <Status value={r.status} label={ANSWERS[r.answer]} /> },
    ],
    balances: [
      { key: "owner", label: "Owner", render: b => <span className="row tight">{flag(b.country)}<Who id={b.owner} /><span className="muted">{words(b.owner_kind)}</span></span> },
      { key: "cents", label: "To spend", numeric: true, render: b => usd(b.cents) },
      { key: "set_aside_cents", label: "Set aside", numeric: true, render: b => usd(b.set_aside_cents) },
      { key: "gstin", label: "GSTIN" },
      { key: "status", label: "Status", render: b => (b.frozen ? <Status value="frozen" /> : null) },
      { key: "actions", label: "", render: b => acts(
        b.frozen
          ? { label: "Unfreeze", title: `Unfreeze the balance of ${b.owner}`, path: `/v1/admin/balances/${b.id}/unfreeze` }
          : { label: "Freeze", title: `Freeze the balance of ${b.owner}`, path: `/v1/admin/balances/${b.id}/freeze`, description: "Nothing can be spent from it until it is unfrozen. Nothing is lost.", danger: true },
        ...(b.mode === "live" && b.cents > 0 ? [{ label: "Refund Unused", title: `Refund unused balance of ${b.owner}`, path: `/v1/admin/balances/${b.id}/refund-unused`, description: "Sent back to the payment method it was added with, newest top-up first. Razorpay keeps what it charged.", amount: "Amount to send back", danger: true }] : []),
      ) },
    ],
    budgets: [
      { key: "holder_id", label: "For", render: b => <Who id={b.holder_id} /> },
      { key: "amount_cents", label: "Budget", render: b => <span className="row tight">{usd(b.amount_cents)}<Status value={b.kind} /><Status value={b.cadence} /></span> },
      { key: "spent_cents", label: "Spent", numeric: true, render: b => usd(b.spent_cents) },
      { key: "held_cents", label: "Set aside", numeric: true, render: b => usd(b.held_cents) },
      { key: "status", label: "Status", render: b => <span className="row tight"><Status value={b.status} />{b.frozen ? <Status value="frozen" /> : null}</span> },
      { key: "actions", label: "", render: b => acts(b.frozen
        ? { label: "Unfreeze", title: `Unfreeze the budget of ${b.holder_id}`, path: `/v1/admin/budgets/${b.id}/unfreeze` }
        : { label: "Freeze", title: `Freeze the budget of ${b.holder_id}`, path: `/v1/admin/budgets/${b.id}/freeze`, danger: true }) },
    ],
    history: historyColumns,
    "admin-actions": historyColumns,
    reconciliations: [
      { key: "day", label: "Day", render: r => dayOf(r.day) },
      { key: "ok", label: "Result", render: r => <span className="row tight"><Status value={r.ok ? "matched" : "mismatch"} />{r.whole_day ? null : <Status value="info" label="Part of the Day" />}</span> },
      { key: "matched", label: "Matched", numeric: true, render: r => r.report.matched },
      { key: "fixed", label: "Fixed", numeric: true, render: r => r.report.fixed },
      { key: "problems", label: "Problems", render: r => (r.report.problems.length ? <ul className="problems">{r.report.problems.map((p: any, i: number) => <li key={i}>{said(p)}</li>)}</ul> : <span className="muted">None</span>) },
      { key: "created_at", label: "Checked", render: r => time(r.created_at) },
    ],
  };
  return (
    <Page wide title={TITLES[what] ?? "Not Found"} parent={{ label: "Admin", href: "/admin" }}>
      {!columns[what] ? <Problem error={new Error("There is no such admin page.")} /> : (
        <Loaded load={load} lines={8}>
          {({ items }) => <Table caption={TITLES[what]} rows={items.filter(row => !row.mode || row.mode === mode)} rowKey={(row: any) => String(row.id ?? row.app_id ?? row.day)} empty={{ title: `No ${TITLES[what].toLowerCase()} yet`, description: "They show here as they happen." }} columns={columns[what]} />}
        </Loaded>
      )}
    </Page>
  );
}
