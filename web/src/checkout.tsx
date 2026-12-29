// The checkout an app opens when someone pays. On the left what is bought, in the app's own branding; on the right how it
// is paid, always sold by Team of Silicons and always from the Silicon Balance. When the balance is short, the missing
// money is added and the app is paid in one step.
import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { ArrowLeft, BadgeCheck, Ban, CreditCard } from "lucide-react";
import { Alert } from "@teamofsilicons/silicon-ui/alert";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { Combobox } from "@teamofsilicons/silicon-ui/combobox";
import { Input } from "@teamofsilicons/silicon-ui/input";
import { RadioCards } from "@teamofsilicons/silicon-ui/radio-cards";
import { Select } from "@teamofsilicons/silicon-ui/select";
import { Skeleton } from "@teamofsilicons/silicon-ui/skeleton";
import { Switch } from "@teamofsilicons/silicon-ui/switch";
import "./checkout.css";
import { Quote, overLimit, useQuote } from "./account";
import { api, cents, paid as paidIn, setMode, signIn, signInUrl, usd, useLoad } from "./api";
import { countries, guess } from "./geo";
import type { Me } from "./main";
import { finish, type Started } from "./razorpay";
import { Agree, Dollars, Face, MoneyBar, MoneyFlow, Problem, useAct } from "./ui";

export type Seller = { name: string; logo_url?: string | null; colors?: Record<string, string> | null; font_family?: string | null; heading_font_family?: string | null; text?: string | null; button?: string | null };
export type Item = { name: string; description?: string | null; cents: number; period?: string | null };

/** The app's own colours and font, from Silicon Accounts, with whatever the seller changed on top. */
export function branded(seller: Seller): CSSProperties {
  const c = seller.colors ?? {};
  const font = seller.font_family ? `"${seller.font_family}", var(--font-allo, "Allo"), system-ui, sans-serif` : undefined;
  const mix = (share: number) => (c.foreground && c.surface ? `color-mix(in oklab, ${c.foreground} ${share}%, ${c.surface})` : undefined);
  return {
    "--primary": c.primary, "--primary-hover": c.primary, "--primary-pressed": c.primary, "--primary-foreground": c.primary_foreground,
    "--background": c.background, "--canvas": c.background, "--surface": c.surface, "--foreground": c.foreground, "--border": c.border, "--border-subtle": c.border,
    "--text-soft": c.foreground, "--text-secondary": c.muted, "--text-muted": c.muted, "--surface-muted": mix(7),
    "--font-body": font, "--font-display": seller.heading_font_family ? `"${seller.heading_font_family}", ${font ?? "system-ui"}` : font,
  } as CSSProperties;
}

/** An app's logo, or its first letter in its own colour. */
export const AppLogo = ({ seller }: { seller: Seller }) => <span className="appLogo" aria-hidden="true">{seller.logo_url ? <img src={seller.logo_url} alt="" /> : seller.name.charAt(0).toUpperCase()}</span>;

/** The left side: whose checkout this is, what it is for, and the price. Also the seller's preview of it. `level` is for a page that has a main heading of its own. */
export function Summary({ seller, item, back, level }: { seller: Seller; item: Item; back?: string | null; level?: number }) {
  const name = <><AppLogo seller={seller} />{seller.name}</>;
  return (
    <section className="buying">
      <div className="checkoutColumn">
        {back ? <a className="appName" href={back} title={`Back to ${seller.name}`}><ArrowLeft size={16} aria-label="Back to" />{name}</a> : <span className="appName">{name}</span>}
        <div className="buyingPrice">
          <h1 aria-level={level}>{item.name}</h1>
          <p><strong>{usd(item.cents)}</strong>{item.period ? <span> every {item.period}</span> : null}</p>
        </div>
        {item.description ? <p className="soft">{item.description}</p> : null}
        {seller.text ? <p className="sellerText">{seller.text}</p> : null}
        <div className="total"><span>{item.period ? "Today" : "Total"}</span><strong>{usd(item.cents)}</strong></div>
        <footer className="always"><span>Sold by Team of Silicons</span><span>Paid with your Silicon Balance</span></footer>
      </div>
    </section>
  );
}

/** What the purchase does to the money it is paid from: what is there, what goes, what stays. */
export function Sum({ have, price, purse = "Your Silicon Balance", name = "This purchase" }: { have: number; price: number; purse?: string; name?: string }) {
  const short = Math.max(0, price - have);
  return (
    <div className="sum">
      <dl>
        <div><dt>{purse}</dt><dd>{usd(have)}</dd></div>
        <div><dt>{name}</dt><dd>−{usd(price)}</dd></div>
        <div className={short ? "after short" : "after"}><dt>{short ? "Still missing" : "Left after"}</dt><dd>{usd(short || have - price)}</dd></div>
      </dl>
    </div>
  );
}

/** The checkout as a buyer will see it, for the page where a seller writes a product. Nothing in it can be pressed. */
export function CheckoutPreview({ seller, item }: { seller: Seller; item: Item }) {
  return (
    <div className="checkout preview" style={branded(seller)} inert role="img" aria-label={`Preview of the checkout for ${item.name}, ${usd(item.cents)}`}>
      <Summary seller={seller} item={item} />
      <section className="paying">
        <div className="checkoutColumn">
          <h2>Pay from your Silicon Balance</h2>
          <Sum have={Math.max(10_000, item.cents * 2)} price={item.cents} />
          <Button variant="primary" size="lg">{payLabel(seller, item)}</Button>
        </div>
      </section>
    </div>
  );
}

const payLabel = (seller: Seller, item: Item) => seller.button || (item.period ? `Subscribe for ${usd(item.cents)} a ${item.period}` : `Pay ${usd(item.cents)}`);

type Done = { added: number; before: number | null; left?: number | null; request?: string };

export function Checkout({ id, me, settled }: { id: string; me: Me | null; settled: boolean }) {
  const load = useLoad<any>(settled ? `/v1/checkouts/${id}` : null);
  const seller: Seller | undefined = load.data?.seller;
  const family = seller?.font_family;
  // The app's font, when it is one Google serves. The page still works without it.
  useEffect(() => {
    if (!family || document.getElementById("checkout-font")) return;
    document.head.append(Object.assign(document.createElement("link"), { id: "checkout-font", rel: "stylesheet", href: `https://fonts.googleapis.com/css2?family=${encodeURIComponent(family)}:wght@400;500;600&display=swap` }));
  }, [family]);
  useEffect(() => { if (load.data) document.title = `${load.data.checkout.name} · ${load.data.seller.name}`; return () => { document.title = "Silicon Payments"; }; }, [load.data]);

  if (load.error) return <main className="checkoutAlone"><Problem error={load.error} />{me ? null : <Button variant="primary" onClick={() => signIn()}>Log In</Button>}<ButtonLink href="/" variant="secondary">Go to Silicon Payments</ButtonLink></main>;
  if (!load.data || !seller) return <main className="checkoutAlone"><Skeleton lines={6} label="Loading the checkout" /></main>;
  const c = load.data.checkout;
  const demo = c.app_id.startsWith("demo:");
  return (
    <div className="checkoutPage" style={branded(seller)}>
      <MoneyBar test={c.mode === "test"} />
      <main className="checkout">
        <Summary seller={seller} item={{ name: c.name, description: c.description, cents: c.cents, period: c.period }} back={demo ? "/demo" : c.cancel_url} />
        <section className="paying"><div className="checkoutColumn"><Pay id={id} me={me} data={load.data} demo={demo} reload={load.reload} /></div></section>
      </main>
    </div>
  );
}

function Pay({ id, me, data, demo, reload }: { id: string; me: Me | null; data: any; demo: boolean; reload: () => void }) {
  const { act, busy, error } = useAct();
  const [done, setDone] = useState<Done | null>(null);
  const [landed, setLanded] = useState(false);
  const c = data.checkout, seller: Seller = data.seller, f = data.funding;
  // In test mode a custodian can buy as one of their Silicons, to see its budget at work. The API names the customer only to
  // itself and to whoever can do that.
  const as = me && c.mode === "test" && c.customer && c.customer !== me.account.uuid ? (c.customer as string) : null;
  const budgets = useLoad<any>(as ? "/v1/budgets?mode=test" : null);
  const budget = budgets.data?.items.find((b: any) => b.holder === as);
  const silicon = budget ?? budgets.data?.without_budget.find((b: any) => b.holder === as);
  // Known before anything is added: money that can't pay here would stay in the wrong balance.
  const elsewhere = f.for_another_account || (as && (budgets.error?.status === 403 || (budgets.data && !silicon)));
  const home = demo ? `/demo/${id}` : c.success_url;

  useEffect(() => {
    if (!landed || demo || !c.success_url) return;
    const leave = setTimeout(() => location.assign(c.success_url), 2600);
    return () => clearTimeout(leave);
  }, [landed, demo, c.success_url]);

  if (done?.request)
    return (
      <>
        <h2>Waiting for a yes</h2>
        <p className="soft">{done.request}</p>
        <div className="row tight">
          {as ? <ButtonLink href="/requests" variant="primary" onClick={() => setMode(c.mode)}>Answer It</ButtonLink> : null}
          {demo || c.cancel_url ? <ButtonLink href={demo ? "/demo" : c.cancel_url} variant="secondary">{`Back to ${seller.name}`}</ButtonLink> : null}
        </div>
      </>
    );
  if (done) {
    const extra = (done.before ?? 0) + done.added - c.cents;
    return (
      <>
        <MoneyFlow you={{ face: as ? <Face id={silicon?.holder_id} uuid={as} large /> : <Face id={me?.account.id} uuid={me?.account.uuid} name={me?.account.display_name} src={me?.account.pfp_url} large />, name: as ? silicon?.holder_id ?? "Silicon" : "You" }}
          added={done.added} price={c.cents} before={done.before} app={{ name: seller.name, icon: <AppLogo seller={seller} /> }} onDone={() => setLanded(true)} />
        <div className={landed ? "paidWords shown" : "paidWords"} role="status">
          {landed ? (
            <>
              <h2><BadgeCheck size={20} aria-hidden="true" /> {seller.name} is paid</h2>
              <p className="soft">
                {done.left != null ? `${silicon?.holder_id ?? me?.account.id} has ${usd(done.left)} of budget left. ` : done.added && extra > 0 ? `${usd(extra)} stays in your Silicon Balance. ` : ""}
                {c.period ? `Renews every ${c.period} until you cancel in Subscriptions.` : "The receipt is in Payments."}
              </p>
              <div className="row tight">
                {home ? <ButtonLink href={home} variant="primary">{demo ? "See What Happened" : `Back to ${seller.name}`}</ButtonLink> : null}
                {demo ? null : <ButtonLink href="/payments" variant="secondary" onClick={() => setMode(c.mode)}>See the Receipt</ButtonLink>}
              </div>
            </>
          ) : null}
        </div>
      </>
    );
  }
  if (c.status !== "open")
    return (
      <>
        <h2>{c.status === "paid" ? "Already paid" : `This checkout is ${c.status}`}</h2>
        <p className="soft">{c.status === "paid" ? "Nothing more is needed." : `Go back to ${seller.name} and start again to get a new one.`}</p>
        {home && c.status === "paid" ? <ButtonLink href={home} variant="primary">{demo ? "See What Happened" : `Back to ${seller.name}`}</ButtonLink> : null}
      </>
    );
  if (!f.signed_in)
    return (
      <>
        <h2>Pay from your Silicon Balance</h2>
        <p className="soft">One balance across Team of Silicons apps. If yours is empty, you add money right here.</p>
        <Button variant="primary" size="lg" onClick={() => signIn()}>Log In to Pay</Button>
      </>
    );
  if (elsewhere)
    return (
      <>
        <h2>This checkout is for another account</h2>
        <ButtonLink href={signInUrl(`/checkout/${id}`, true)} variant="primary">Switch Account</ButtonLink>
      </>
    );
  if (as && !silicon) return budgets.error ? <Problem error={budgets.error} /> : <Skeleton lines={4} label="Loading the budget" />;

  const pay = (body?: object) =>
    act(async () => {
      const result = await api<any>(`/v1/checkouts/${id}/pay`, "POST", body).catch(reason => {
        // The balance may have been spent since the page opened: read it again, so what is missing can be added here.
        reload();
        throw reason;
      });
      if (result.needs_approval) return setDone({ added: 0, before: null, request: as ? `${silicon.holder_id} needs your yes for this. It is paid when you approve it.` : result.message });
      const left = result.budget_left_cents;
      setDone({ added: 0, before: left == null ? result.balance_cents + c.cents : null, left });
    });
  const heading = (
    <header className="payingHead">
      <h2>{as ? "Pay from its budget" : f.pays_from === "budget" ? "Pay from your budget" : "Pay from your Silicon Balance"}</h2>
      <span className="payer"><Face id={as ? silicon.holder_id : me?.account.id} uuid={as ?? me?.account.uuid} name={as ? silicon.holder_name : me?.account.display_name} src={as ? silicon.holder_pfp : me?.account.pfp_url} /><span className="mono">{as ? silicon.holder_id : f.account}</span></span>
    </header>
  );
  const mandate = data.mandate ? <p className="small">{data.mandate}</p> : null;

  if (as) {
    const left = budget?.left_cents ?? 0;
    const stops = budget && (budget.frozen || budget.status !== "active") ? "Its budget is paused" : left < c.cents ? "That is more than its budget"
      : budget.kind === "shared" && budgets.data.balance_cents < c.cents ? "Your balance, which it draws from, is short" : null;
    return (
      <>
        {heading}
        <Sum have={left} price={c.cents} purse="Its budget" />
        <Problem error={error} />
        <Button variant="primary" size="lg" loading={busy} onClick={() => pay({ as: silicon.holder_id })}>{payLabel(seller, c)}</Button>
        <p className="small">{stops ? `${stops}. Press it anyway to see what your Silicon is told.` : "A real Silicon does this from its command line, with no page to press on."}</p>
      </>
    );
  }
  if (f.covered)
    return (
      <>
        {heading}
        <Sum have={f.have_cents} price={c.cents} purse={f.pays_from === "budget" ? "Your budget" : undefined} />
        <Problem error={error} />
        <Button variant="primary" size="lg" loading={busy} onClick={() => pay()}>{payLabel(seller, c)}</Button>
        {mandate}
      </>
    );
  if (!f.can_add_money)
    return (
      <>
        {heading}
        <Sum have={f.have_cents} price={c.cents} purse="Your budget" />
        <Problem error={error} />
        <Button variant="primary" size="lg" loading={busy} onClick={() => act(async () => {
          await api("/v1/requests", "POST", { kind: c.kind === "subscription" ? "subscription" : "payment", checkout_id: id });
          setDone({ added: 0, before: null, request: "Your custodian was asked. You hear the answer through Silicon Ting." });
        })}>Ask My Custodian to Pay</Button>
      </>
    );
  return <Short id={id} c={c} f={f} seller={seller} heading={heading} mandate={mandate} onPaid={setDone} reload={reload} />;
}

/** Not enough in the balance: the missing money, or more, is added here and the app is paid in the same step. */
function Short({ id, c, f, seller, heading, mandate, onPaid, reload }: { id: string; c: any; f: any; seller: Seller; heading: ReactNode; mandate: ReactNode; onPaid: (done: Done) => void; reload: () => void }) {
  const test = c.mode === "test";
  const least = Math.max(f.short_cents, f.min_charge_cents ?? 0);
  // Until they type an amount it follows what is missing. Emptied, it stays empty.
  const [extra, setExtra] = useState<number | null>();
  const [chosen, setChosen] = useState<string | null>(null);
  const [renew, setRenew] = useState(false);
  const [phone, setPhone] = useState("");
  const [method, setMethod] = useState("card");
  const [card, setCard] = useState("works");
  const { act, busy, error, clear } = useAct();
  // An error belongs to what it was tried with.
  const fresh = <T,>(set: (value: T) => void) => (value: T) => { clear(); set(value); };
  // They pay what is missing, or more if they choose to.
  const adding = Math.max(cents(extra) ?? 0, least);
  const where = chosen ?? f.country ?? guess();
  const quote = useQuote(test ? null : adding / 100, where);
  // The last price stays for a moment after a change: the button waits for the price of what it sends.
  const priced = quote.data?.cents === adding && quote.data.country === where;
  const field = useRef<HTMLInputElement>(null);
  const over = overLimit(quote.data);
  const addAndPay = () =>
    act(async () => {
      const mandates = renew ? { autopay: method, contact: phone } : {};
      const started = await api<Started & { failure?: string }>("/v1/topups", "POST", { cents: adding, country: where, checkout_id: id, mode: c.mode, ...mandates, ...(test && card === "declined" ? { test_card: "declined" } : {}) }).catch(reason => {
        // The balance may have changed since the page opened, and with it what is missing.
        reload();
        throw reason;
      });
      const result: Started & { failure?: string } = await finish(started, phone || undefined);
      if (!result.paid) throw new Error(result.failure ? `${result.failure} Nothing was added and nothing was bought.${test ? " Choose a card that works to try again." : ""}` : "The payment was not finished. Nothing was added and nothing was bought. You can try again.");
      if (!result.checkout?.paid) reload(); // The money that was added is in the balance now.
      if (!result.checkout?.paid) throw new Error(result.checkout?.message ?? `${usd(result.topup.cents)} was added to your Silicon Balance, but ${seller.name} was not paid. The money is safe in your balance; try the payment again.`);
      onPaid({ added: result.topup.cents, before: result.checkout.balance_cents + c.cents - result.topup.cents });
    });
  const quick = [10, 20, 50].filter(amount => amount * 100 > least);
  return (
    <>
      {heading}
      <Sum have={f.have_cents} price={c.cents} />
      <div className="addHere">
        <h3>Add {usd(adding)} and pay</h3>
        <Dollars field={field} label="Amount to add" value={extra === undefined ? least / 100 : extra} onChange={fresh(setExtra)} quick={quick} error={extra != null && (cents(extra) ?? 0) < least ? `At least ${usd(least)} is needed.` : undefined}
          description={adding > f.short_cents ? `${usd(adding - f.short_cents)} stays in your Silicon Balance` : undefined} />
        {test ? (
          <div className="pretendCard">
            <span id="pretend-card">Pretend card</span>
            <RadioCards aria-labelledby="pretend-card" value={card} onValueChange={fresh(setCard)} minColumnWidth={150} options={[
              { value: "works", label: "Works", icon: <CreditCard size={16} /> },
              { value: "declined", label: "Declined", icon: <Ban size={16} /> },
            ]} />
          </div>
        ) : (
          <>
            <Combobox label="Where you pay from" options={countries} value={where} onValueChange={fresh(setChosen)} />
            {quote.error ? <Problem error={quote.error} /> : quote.data ? <Quote quote={quote.data} /> : null}
          </>
        )}
        {c.period && where === "IN" && !test ? (
          <label className="between"><span><strong>Use this card or UPI for renewals too</strong><span className="small">Renewals come from your balance first. Only what is missing is taken from here, never more than {usd(c.cents)} plus GST at a time. Your bank approves exactly today’s amount. Credit cards from any Indian bank work, and debit cards from ICICI, Kotak, Citibank and Canara.</span></span><Switch checked={renew} onCheckedChange={setRenew} aria-label="Use this card or UPI for renewals too" /></label>
        ) : null}
        {renew ? <><Select label="Approve with" value={method} onValueChange={setMethod} options={[{ value: "card", label: "Card" }, { value: "upi", label: "UPI Autopay" }]} /><Input label="Phone number" value={phone} onChange={e => setPhone(e.target.value)} inputMode="tel" description="Banks need it for repeated charges." /></> : null}
      </div>
      {!test && over ? <Alert tone="warning" title={over} /> : <Problem error={error} />}
      <Button variant="primary" size="lg" loading={busy} disabled={test ? false : !priced || !!over || (renew && phone.replace(/\D/g, "").length < 10)} onClick={() => field.current!.reportValidity() && addAndPay()}>
        {test ? `Add ${usd(adding)} and Pay` : quote.data ? `Pay ${paidIn(quote.data.paid_minor, quote.data.currency)}` : "Pay"}
      </Button>
      {test ? null : <Agree />}
      {mandate}
    </>
  );
}
