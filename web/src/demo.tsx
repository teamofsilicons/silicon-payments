// Buying something with pretend money, and then both sides of it: what the buyer got and what the app got and was told.
// Everyone has a demo shop of their own; the checkout, the ledger and the events are the real ones, in test mode.
import { useState } from "react";
import { CalendarClock, ChevronRight, CircleAlert, CreditCard, Package, Play, Plus, Repeat, Store, Undo2, X } from "lucide-react";
import { Accordion } from "@teamofsilicons/silicon-ui/accordion";
import { Alert } from "@teamofsilicons/silicon-ui/alert";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { JsonViewer } from "@teamofsilicons/silicon-ui/json-viewer";
import "./demo.css";
import { AppLogo } from "./checkout";
import { api, day, navigate, setMode, time, usd, useLoad } from "./api";
import { guess } from "./geo";
import type { Me } from "./main";
import { Box, Breakdown, Face, Facts, Loaded, MoneyFlow, Page, Problem, Row, Rows, Section, Status, useAct } from "./ui";

const shopOf = (me: Me) => `/v1/apps/demo:${me.account.uuid}`;
type Buyer = { uuid: string; id: string; name?: string | null; src?: string | null; cents: number; budget: boolean; paused?: boolean };

export function Demo({ me }: { me: Me }) {
  const shop = shopOf(me);
  const products = useLoad<{ items: any[] }>(`${shop}/products?mode=test`);
  const balance = useLoad<any>("/v1/balance?mode=test");
  const budgets = useLoad<any>("/v1/budgets?mode=test");
  const earlier = useLoad<{ items: any[] }>(`${shop}/checkouts?mode=test&limit=20`);
  const [who, setWho] = useState(me.account.uuid);
  const [buying, setBuying] = useState("");
  const { act, busy, error } = useAct();
  const mine: Buyer = { uuid: me.account.uuid, id: me.account.id, name: me.account.display_name, src: me.account.pfp_url, cents: balance.data?.spendable_cents ?? 0, budget: true };
  const silicons: Buyer[] = [...(budgets.data?.items ?? []), ...(budgets.data?.without_budget ?? [])]
    .filter((b: any) => b.holder_id?.startsWith("si:"))
    .map((b: any) => ({ uuid: b.holder, id: b.holder_id, name: b.holder_name, src: b.holder_pfp, cents: b.left_cents ?? 0, budget: b.amount_cents != null, paused: b.frozen || b.status === "paused" }));
  const buyer = [mine, ...silicons].find(b => b.uuid === who) ?? mine;
  const paid = (earlier.data?.items ?? []).filter(c => c.status === "paid").slice(0, 5);

  const buy = (product: any) => {
    setBuying(product.id);
    void act(async () => {
      const { checkout } = await api<any>(`${shop}/checkouts`, "POST", { product_id: product.id, mode: "test", customer: buyer.id });
      setMode("test"); // The request, the receipt and the subscription are in pages that follow the switch.
      navigate(`/checkout/${checkout.id}`);
    });
  };
  return (
    <Page title="Try a Demo" actions={<ButtonLink href="/sell/demo" variant="secondary" size="sm">Open the Shop</ButtonLink>}>
      <Problem error={error} />
      <fieldset className="buyers">
        <legend>Who is buying?</legend>
        <div>
          {[mine, ...silicons].map(b => (
            <label key={b.uuid} className="buyer">
              <input type="radio" name="buyer" value={b.uuid} checked={b.uuid === buyer.uuid} onChange={() => setWho(b.uuid)} />
              <Face id={b.id} uuid={b.uuid} name={b.name} src={b.src} />
              <span className="whoText"><span className="whoName">{b === mine ? "You" : b.name || b.id}</span><span className="muted">{!b.budget ? "No budget" : b.paused ? "Paused" : usd(b.cents)}</span></span>
            </label>
          ))}
        </div>
      </fieldset>
      {buyer !== mine && !buyer.budget ? (
        <Alert tone="info" title={`${buyer.id} has no pretend budget yet`}>
          <Button size="sm" variant="secondary" loading={busy} onClick={() => act(() => api(`/v1/budgets/${encodeURIComponent(buyer.id)}`, "PUT", { mode: "test", cents: 2_000, kind: "shared", cadence: "once" }).then(budgets.reload), `${buyer.id} has a pretend budget of $20`)}>Give It $20</Button>
        </Alert>
      ) : null}
      <Loaded load={products} lines={8}>
        {({ items }) => (
          <ul className="cards">
            {items.filter(p => p.active !== false).map(p => (
              <li key={p.id} className="card shelf">
                <span className="cardName">{p.name}</span>
                <span className="price"><strong>{usd(p.cents)}</strong>{p.period ? <span className="muted"> a {p.period}</span> : null}</span>
                <span className="soft">{p.description}</span>
                <Button variant="primary" loading={busy && buying === p.id} disabled={busy} onClick={() => buy(p)}>{p.period ? "Subscribe" : "Buy"}</Button>
              </li>
            ))}
          </ul>
        )}
      </Loaded>
      <Section title="More to Try" description="A checkout does something different when the money is short. These change your pretend balance only.">
        <Rows>
          <Row icon={<Plus size={16} />} tone="in" title="Fill your pretend balance" detail={balance.data ? `${usd(balance.data.spendable_cents)} in it now` : " "}
            end={<Button size="sm" variant="secondary" loading={busy && !buying} onClick={() => { setBuying(""); void act(() => api("/v1/topups", "POST", { cents: 5_000, mode: "test", country: balance.data?.country ?? guess() }).then(balance.reload), "$50 of pretend money added"); }}>Add $50</Button>} />
          <Row icon={<CreditCard size={16} />} title="See a card being declined" detail="Buy the company licence until your balance can’t cover it, then choose the card that is declined" />
          <Row icon={<CircleAlert size={16} />} title="See a budget say no" detail="Choose one of your Silicons and buy more than its budget" />
        </Rows>
      </Section>
      {paid.length ? (
        <Section title="Earlier Demos">
          <Rows>{paid.map(c => <Row key={c.id} icon={c.period ? <Repeat size={16} /> : <Package size={16} />} title={c.name} detail={time(c.paid_at ?? c.created_at)} amount={usd(c.cents)} href={`/demo/${c.id}`} />)}</Rows>
        </Section>
      ) : null}
    </Page>
  );
}

const EVENT_WORDS: Record<string, string> = {
  "payment.paid": "It was paid", "payment.refunded": "It was refunded", "subscription.created": "Someone subscribed", "subscription.renewed": "It renewed",
  "subscription.past_due": "It could not renew", "subscription.cancelled": "It was cancelled",
};

export function DemoResult({ me, id }: { me: Me; id: string }) {
  const shop = shopOf(me);
  const checkout = useLoad<any>(`${shop}/checkouts/${id}`);
  const c = checkout.data?.checkout ?? checkout.data;
  return (
    <Page title="What Just Happened" parent={{ label: "Try a Demo", href: "/demo" }}>
      <Loaded load={checkout} lines={8}>
        {() => (c.payment_id ? <Both shop={shop} c={c} /> : <Alert tone="info" title="This checkout has not been paid yet"><ButtonLink size="sm" variant="secondary" href={`/checkout/${id}`} onClick={() => setMode("test")}>Open It</ButtonLink></Alert>)}
      </Loaded>
    </Page>
  );
}

function Both({ shop, c }: { shop: string; c: any }) {
  const sale = useLoad<any>(`${shop}/payments/${c.payment_id}`);
  const subscriptions = useLoad<{ items: any[] }>(c.subscription_id ? `${shop}/subscriptions?mode=test` : null);
  const payments = useLoad<{ items: any[] }>(c.subscription_id ? `${shop}/payments?mode=test` : null);
  const events = useLoad<{ items: any[] }>(`${shop}/deliveries?mode=test&limit=100`);
  const [play, setPlay] = useState(0);
  const { act, busy, error } = useAct();
  const s = subscriptions.data?.items.find(item => item.id === c.subscription_id);
  const again = () => (sale.reload(), subscriptions.reload(), payments.reload(), events.reload());
  // Every event that names this purchase, the newest first.
  const about = (events.data?.items ?? []).filter(e => [c.id, c.payment_id, c.subscription_id].some(ref => ref && JSON.stringify(e.body).includes(ref)));
  const change = (path: string, body: object, said: string) => act(() => api(`${shop}${path}`, "POST", body).then(again), said);
  /** A real renewal, so it fails by itself when the money is not there. */
  const renew = (said: string) => act(async () => {
    const { result } = await api<any>(`${shop}/subscriptions/${s!.id}/renew`, "POST", {});
    again();
    if (result.status === "renewed") return;
    const silicon = s!.subscriber_id.startsWith("si:");
    const budget = silicon ? (await api<any>("/v1/budgets?mode=test")).items.find((b: any) => b.holder_id === s!.subscriber_id) : null;
    if (!silicon || budget?.left_cents >= s!.cents) throw new Error(`There is less than ${usd(s!.cents)} of pretend money to renew with. Fill your balance on Try a Demo, then pay it here.`);
    setMode("test"); // Budgets follows the switch, and this is about the pretend one.
    throw new Error(`${s!.subscriber_id} has less than ${usd(s!.cents)} of budget left. Raise its budget in Budgets, then pay it here.`);
  }, said);
  return (
    <Loaded load={sale} lines={8}>
      {({ payment: p, breakdown, hold }) => {
        const silicon = p.buyer_id?.startsWith("si:");
        const purse = !s?.via_budget ? "the balance" : silicon ? "its budget" : "your budget";
        const renewals = (payments.data?.items ?? []).filter(x => x.subscription_id === c.subscription_id && x.id !== p.id);
        return (
          <>
            <div className="replay">
              <MoneyFlow key={play} you={{ face: <Face id={p.buyer_id} uuid={p.buyer} large />, name: silicon ? p.buyer_id : "You" }} price={p.cents} before={null}
                app={{ name: "Demo Shop", icon: <AppLogo seller={{ name: "Demo Shop" }} /> }} />
              <Button size="xs" variant="soft" onClick={() => setPlay(n => n + 1)}><Play size={12} /> Play Again</Button>
            </div>
            <div className="two">
              <Section title={silicon ? "What the Silicon Got" : "What You Got"} actions={<a className="seeAll" href={`/payments/${p.id}`} onClick={() => setMode("test")}>Receipt<ChevronRight size={16} aria-hidden="true" /></a>}>
                <Box className="slip">
                  <Facts items={[
                    [c.name, usd(p.cents)],
                    ["Paid by", <span className="mono">{p.buyer_id}</span>],
                    ["When", time(p.created_at)],
                    ["Refunded", p.refunded_cents ? `+${usd(p.refunded_cents)}` : null],
                    ["Subscription", s ? <Status value={s.cancel_at_period_end && s.status === "active" ? "cancelling" : s.status} label={s.status === "active" ? `${s.cancel_at_period_end ? "Ends" : "Renews"} ${day(s.period_end)}` : undefined} /> : null],
                    ["Renewals", renewals.length ? `${renewals.length}, ${usd(renewals.reduce((sum, x) => sum + x.cents, 0))}` : null],
                  ]} />
                  <span className="always"><span>Sold by Team of Silicons</span><span>Paid with your Silicon Balance</span></span>
                </Box>
              </Section>
              <Section title="What the App Got">
                <Box>
                  {/* What is left after refunds only says something once there is one. */}
                  <Breakdown lines={p.refunded_cents ? breakdown.map((line: any) => (line.label === "Fee returned to you" ? { ...line, label: "Fee returned to the app" } : line)) : breakdown.filter((line: any) => line.label !== "Net earnings")} />
                  {p.refunded_cents < p.cents && (hold?.until || hold?.available_at) ? <p className="muted">Held until {day(hold.until ?? hold.available_at)}, then it can be paid out.</p> : null}
                </Box>
              </Section>
            </div>
            <Section title="Now Try">
              <Problem error={error} />
              <Rows>
                {s && s.status !== "cancelled" && !s.cancel_at_period_end ? (
                  <>
                    {s.status === "past_due" ? (
                      <Row icon={<CircleAlert size={16} />} tone="danger" title="The renewal failed" detail="The buyer is told, and it is tried again for 3 days. Then it ends."
                        end={<Button size="sm" variant="secondary" loading={busy} onClick={() => renew("Paid. It is active again")}>Pay It Now</Button>} />
                    ) : (
                      <>
                        <Row icon={<CalendarClock size={16} />} title="Renew it now" detail={`As if today were the day. It comes from ${purse}, with nobody pressing anything`}
                          end={<Button size="sm" variant="secondary" loading={busy} onClick={() => renew("It renewed")}>Renew Now</Button>} />
                        <Row icon={<CircleAlert size={16} />} title="Make the next renewal fail" detail={`As if ${purse} were empty on the day`}
                          end={<Button size="sm" variant="secondary" loading={busy} onClick={() => change(`/subscriptions/${s.id}/renew`, { fail: true }, "The renewal failed")}>Make It Fail</Button>} />
                      </>
                    )}
                    {s.status === "past_due" ? null : <Row icon={<X size={16} />} title="Cancel it" detail={`It stays active until ${day(s.period_end)}`} end={<Button size="sm" variant="secondary" loading={busy} onClick={() => change(`/subscriptions/${s.id}/cancel`, { reason: "Cancelled in the demo" }, "It will not renew")}>Cancel</Button>} />}
                  </>
                ) : null}
                {p.refunded_cents < p.cents ? <Row icon={<Undo2 size={16} />} title="Refund it" detail="The app gives the money back, and gets its fee back too" end={<Button size="sm" variant="secondary" loading={busy} onClick={() => change(`/payments/${p.id}/refund`, { reason: "Refunded in the demo" }, `${usd(p.cents - p.refunded_cents)} was refunded`)}>Refund It</Button>} /> : null}
                <Row icon={<Store size={16} />} title="See the seller’s side" detail="Sales, customers and earnings, as an app’s author sees them" href={`/sell/demo/payments/${p.id}`} />
              </Rows>
            </Section>
            <Section title="What the App Was Told" description="A real app gets these on its webhook, signed, seconds after each thing happens. The demo shop has no server, so they are kept here.">
              <Loaded load={events}>
                {() => about.length ? <Box className="events"><Accordion defaultOpen={0} items={about.map(e => ({ title: EVENT_WORDS[e.type] ? `${EVENT_WORDS[e.type]} (${e.type})` : e.type, content: <JsonViewer key={e.id} data={e.body} rootName="event" defaultExpandDepth={3} searchable={false} showPath={false} /> }))} /></Box> : <p className="muted">Nothing yet.</p>}
              </Loaded>
            </Section>
          </>
        );
      }}
    </Loaded>
  );
}
