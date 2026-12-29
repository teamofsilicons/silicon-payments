// What a Carbon, an org or a Silicon does with its own money, one page each: adding it, giving it to Silicons, answering
// them, and what it was spent on. The first page is in home.tsx.
import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { Ban, Bot, Check, CreditCard, Ellipsis, Inbox, Info, LayoutGrid, Pause, Play, Printer, ReceiptText, Repeat, ShieldCheck, Trash2, Undo2 } from "lucide-react";
import { Accordion } from "@teamofsilicons/silicon-ui/accordion";
import { Alert } from "@teamofsilicons/silicon-ui/alert";
import { BarChart } from "@teamofsilicons/silicon-ui/bar-chart";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { Combobox } from "@teamofsilicons/silicon-ui/combobox";
import { DropdownMenuContent, DropdownMenuItem, DropdownMenuRoot, DropdownMenuSeparator, DropdownMenuTrigger } from "@teamofsilicons/silicon-ui/dropdown-menu";
import { EmptyState } from "@teamofsilicons/silicon-ui/empty-state";
import { Input } from "@teamofsilicons/silicon-ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@teamofsilicons/silicon-ui/popover";
import { RadioCards } from "@teamofsilicons/silicon-ui/radio-cards";
import SegmentedControl from "@teamofsilicons/silicon-ui/segmented-control";
import { Select } from "@teamofsilicons/silicon-ui/select";
import { Switch } from "@teamofsilicons/silicon-ui/switch";
import { Textarea } from "@teamofsilicons/silicon-ui/textarea";
import { Tooltip } from "@teamofsilicons/silicon-ui/tooltip";
import "./account.css";
import { api, cents, day, navigate, paid as paidIn, time, usd, useLoad, useMode, useQuery, words } from "./api";
import { countries, guess } from "./geo";
import { until } from "./home";
import type { Me } from "./main";
import { finish, type Started } from "./razorpay";
import { Activity, Agree, Ask, Bar, Box, CardHead, Dollars, enterChooses, Face, Facts, Loaded, MoneyFlow, Page, Problem, Row, Rows, Section, Stat, Stats, Status, useAct } from "./ui";

/** What was bought: the first letter of its app. */
const Bought = ({ app, seller }: { app: string; seller?: string | null }) => <span className="rowIcon bought" aria-hidden="true">{[...(seller || app)][0]?.toUpperCase()}</span>;

/** A Carbon manages their own balance, an org's owners and admins the org's. Everyone else spends from a budget. */
const manages = (me: Me) => me.kind === "carbon" && (!me.org || me.org.admin);
const FromBudget = () => <EmptyState icon={<Bot size={16} />} title="You spend from a budget" description="Whoever gave it to you manages the money. You can ask them for more." action={<ButtonLink href="/" variant="primary">Go to Home</ButtonLink>} />;

/** A form that opens on something. It starts from what is saved every time (`turn` is its key) and keeps its words while it closes. */
function useForm<T>(first: T | null = null) {
  const [form, setForm] = useState({ on: first, open: first !== null, turn: 0 });
  return { ...form, show: (on: T) => setForm({ on, open: true, turn: form.turn + 1 }), close: () => setForm(now => ({ ...now, open: false })) };
}

/** A dialog opened from a menu waits until the menu is gone, so that focus comes back to the menu's button and not to an item that no longer exists. */
const afterMenu = (then: () => void): unknown => requestAnimationFrame(() => (document.querySelector('[role="menu"]') ? afterMenu(then) : then()));

// ---------------------------------------------------------------- adding money

/** Amount and country, with what it costs in the buyer's own currency. Shared with the checkout. */
export function useQuote(dollars: number | null, countryCode: string) {
  const [asked, setAsked] = useState<string | null>(null);
  const amount = cents(dollars);
  useEffect(() => {
    const wait = setTimeout(() => setAsked(amount && countryCode ? `/v1/quote?cents=${amount}&country=${countryCode}` : null), 250);
    return () => clearTimeout(wait);
  }, [amount, countryCode]);
  return useLoad<any>(asked);
}

export function Quote({ quote }: { quote: any }) {
  return (
    <>
      {quote.currency !== "USD" ? (
        <Tooltip content={`1 USD = ${quote.fx_rate.toFixed(2)} ${quote.currency}, today's rate`} side="top">
          <button type="button" className="rateHint">USD to {quote.currency}</button>
        </Tooltip>
      ) : null}
      <Facts
        items={[
          ["Goes into your balance", usd(quote.cents)],
          [quote.tax_label || "Tax", quote.tax_minor ? paidIn(quote.tax_minor, quote.currency) : null],
          ["You pay", <strong>{paidIn(quote.paid_minor, quote.currency)}</strong>],
        ]}
      />
    </>
  );
}
/** Razorpay takes at most this much in one payment; said before the buyer presses Pay. */
export const overLimit = (quote: any) => (quote?.max_minor && quote.paid_minor > quote.max_minor ? `One payment can be at most ${paidIn(quote.max_minor, quote.currency)}, GST included. Add the money in smaller parts.` : null);

const unpaid = "The payment was not finished, so nothing was added. You can try again.";

/** Money arriving: it travels into the Silicon Balance, and only then the page says so and what can be done next. */
function Arrived({ added, before, owner, note, children }: { added: number; before: number | null; owner?: { id?: string; name?: string }; note?: string; children: ReactNode }) {
  const [landed, setLanded] = useState(false);
  return (
    <div className="arrived">
      <MoneyFlow you={{ face: <Face id={owner?.id} name={owner?.name} large />, name: owner?.name ?? "You", note }} added={added} before={before} onDone={() => setLanded(true)} />
      <div className="arrivedWords" role="status">
        {landed ? <><h2><Check size={20} aria-hidden="true" /> {usd(added)} added</h2><div className="row center">{children}</div></> : null}
      </div>
    </div>
  );
}

export function AddMoney() {
  const mode = useMode();
  const test = mode === "test";
  const preset = Number(useQuery().get("amount")) || 25;
  const balance = useLoad<any>(`/v1/balance?mode=${mode}`);
  const [dollars, setDollars] = useState<number | null>(preset);
  const [chosen, setChosen] = useState<string | null>(null);
  const [card, setCard] = useState("works");
  const where = chosen ?? balance.data?.country ?? guess();
  const quote = useQuote(dollars, where);
  // The last price stays while the next one is asked for, so the button under it doesn't jump. It can only be pressed for the amount it shows.
  const [last, setLast] = useState<any>(null);
  useEffect(() => { if (quote.data) setLast(quote.data); }, [quote.data]);
  const price = cents(dollars) && where ? quote.data ?? last : null;
  const ready = price?.cents === cents(dollars) && price?.country === where;
  const over = test ? null : overLimit(price);
  const { act, busy, error } = useAct();
  const [done, setDone] = useState<Started | null>(null);
  useEffect(() => setDone(null), [mode]); // pretend money that arrived is not shown as real money
  // An error belongs to what it was tried with; it goes away once any of it changes.
  const [tried, setTried] = useState("");
  const entered = `${dollars}|${where}|${card}|${mode}`;
  const pay = (event: FormEvent) => {
    event.preventDefault();
    void act(async () => {
      setTried(entered);
      const started = await api<Started & { failure?: string }>("/v1/topups", "POST", { cents: cents(dollars), country: where, mode, ...(test && card === "declined" ? { test_card: "declined" } : {}) });
      const result: Started & { failure?: string } = await finish(started);
      if (!result.paid) throw new Error(result.failure ? `${result.failure} Nothing was added.${test ? " Choose the card that works to try again." : ""}` : unpaid);
      setDone(result);
    });
  };
  const home = { label: "Home", href: "/" };
  if (done)
    return (
      <Page title="Add Money" parent={home}>
        <Arrived added={done.topup.cents} before={balance.data?.spendable_cents ?? null} owner={balance.data?.owner} note={test ? undefined : done.you_pay}>
          <ButtonLink href="/budgets" variant="primary">Give a Budget</ButtonLink>
          {test ? <ButtonLink href="/demo" variant="secondary">Try a Demo</ButtonLink> : <ButtonLink href="/" variant="secondary">Go to Home</ButtonLink>}
          <Button variant="ghost" onClick={() => { setDone(null); balance.reload(); }}>Add More</Button>
        </Arrived>
      </Page>
    );
  if (balance.data?.view === "budget")
    return <Page title="Add Money" parent={home}><FromBudget /></Page>;
  return (
    <Page title="Add Money" parent={home}>
      <div className="narrow">
        {balance.data?.frozen ? <Alert tone="danger" title="This balance is frozen">Money can’t be added for now. Write to payments@teamofsilicons.com to sort it out.</Alert> : <form className="form" onSubmit={pay} onKeyDown={enterChooses}>
          <Dollars label="Amount" value={dollars} onChange={setDollars} quick={[10, 25, 50, 100]} />
          <Combobox label="Where you pay from" options={countries} value={where} onValueChange={setChosen} />
          {test ? (
            <RadioCards aria-label="Pretend card" value={card} onValueChange={setCard} minColumnWidth={220} options={[
              { value: "works", label: "Card that works", icon: <CreditCard size={16} /> },
              { value: "declined", label: "Card that is declined", icon: <Ban size={16} /> },
            ]} />
          ) : null}
          {quote.error ? <Problem error={quote.error} /> : price ? <Box className={ready ? "" : "waiting"}><Quote quote={price} /></Box> : null}
          {over ? <Alert tone="warning" title={over} /> : <Problem error={tried === entered ? error : null} />}
          <Button type="submit" variant="primary" size="lg" loading={busy} disabled={!ready || !!quote.error || !!over}>
            {test ? `Add ${usd(cents(dollars))} of Pretend Money` : price ? `Pay ${paidIn(price.paid_minor, price.currency)}` : "Pay"}
          </Button>
          {test ? null : (
            <p className="paidBy">
              {where === "IN" ? "With UPI, a card or netbanking" : "With a card"}, through Razorpay
              <Popover>
                <PopoverTrigger className="about" aria-label="About getting it back"><Info size={14} aria-hidden="true" /></PopoverTrigger>
                <PopoverContent align="end" className="aboutText">Unused money can be sent back to where it came from: write to payments@teamofsilicons.com.</PopoverContent>
              </Popover>
            </p>
          )}
          {test ? null : <Agree />}
        </form>}
        {test || !balance.data ? null : <AutoTopUp country={where} suggested={dollars} onPaid={setDone} />}
      </div>
    </Page>
  );
}

/** Indian bank rules: a bigger charge has to be approved every time, so it can't repeat by itself. In paise. */
const BANK_LIMIT = 1_500_000;

/** The same amount every month: one switch, and what the bank needs to know once it is on. */
function AutoTopUp({ country, suggested, onPaid }: { country: string; suggested: number | null; onPaid: (paid: Started) => void }) {
  const auto = useLoad<any>("/v1/auto-topup");
  const [open, setOpen] = useState(false);
  const [dollars, setDollars] = useState<number | null>(null);
  const [phone, setPhone] = useState("");
  const [method, setMethod] = useState("card");
  const stopping = useForm<true>();
  const { act, busy, error, clear } = useAct();
  // Banks only approve repeated charges in rupees, so the country is always India.
  const quote = useQuote(open ? dollars : null, "IN");
  const set = auto.data?.auto_topup;
  const on = !!set && set.status !== "off";
  const elsewhere = !on && country !== "IN";
  const costs = quote.data?.paid_minor;
  // The last price stays for a moment after a change: the button waits for the price of what it sends.
  const priced = !!costs && quote.data.cents === cents(dollars);
  // The bank approved an exact rupee amount: a bigger one is approved again.
  const fits = on && set.status === "active" && (costs ?? 0) <= (set.max_minor ?? 0); // until the price is known, nothing asks for a new approval
  const show = () => { setDollars(on ? set.cents / 100 : suggested ?? 25); setOpen(true); };
  const hide = () => { clear(); setOpen(false); };
  const save = (event: FormEvent) => {
    event.preventDefault();
    void act(async () => {
      const saved = await api<any>("/v1/auto-topup", "PUT", { cents: cents(dollars), country: "IN" });
      if (saved.auto_topup.status === "pending") {
        // The bank needs one approval. That first payment is the first top-up.
        const done = await finish(await api<Started>("/v1/topups", "POST", { cents: cents(dollars), country: "IN", auto_topup: true, autopay: method, contact: phone }), phone);
        auto.reload();
        if (!done.paid) throw new Error("The approval was not finished, so auto top-up is not on yet. Nothing was taken.");
        return onPaid(done);
      }
      auto.reload();
      setOpen(false);
    }, "Auto top-up saved");
  };
  const detail = !on ? (elsewhere ? "Only when you pay from India, for now" : "The same amount, approved once with your bank")
    : `${set.status === "pending" ? "Waiting for your approval" : `Next ${until(set.next_at)}, ${day(set.next_at)}`}${set.last_error ? `. Last try failed: ${set.last_error}` : ""}`;
  return (
    <Section title="Auto Top-Up" description="Your bank approves today’s rupee amount once, and the same dollars are added every month until you stop it. If they cost more rupees one month, nothing is added that month unless you approve again. Banks warn you a day ahead, so the money arrives a day or two after its date.">
      <Loaded load={auto} lines={2}>
        {() => (
          <Rows>
            <Row icon={<Repeat size={16} />} tone={on ? "in" : ""} title={on ? `${usd(set.cents)} every month` : "Add money every month"} detail={detail}
              end={
                <>
                  {on && !open ? <Button size="sm" variant="secondary" onClick={show}>{set.status === "pending" ? "Approve" : "Change"}</Button> : null}
                  <Switch checked={on || open} disabled={elsewhere || busy} aria-label="Add money every month" onCheckedChange={next => (next ? show() : on ? stopping.show(true) : hide())} />
                </>
              } />
            {open ? (
              <li>
                <form className="form unfolded" onSubmit={save}>
                  <Dollars label="Every month, add" value={dollars} onChange={setDollars}
                    error={costs > BANK_LIMIT ? "Above ₹15,000 a bank has to ask you every time. Choose a smaller amount." : undefined}
                    description={costs ? `Your bank approves exactly ${paidIn(costs, "INR")} a month, GST included` : undefined} />
                  {fits ? null : (
                    <>
                      <Select label="Approve with" value={method} onValueChange={setMethod} options={[{ value: "card", label: "Card" }, { value: "upi", label: "UPI Autopay" }]}
                        description={method === "card" ? "Credit cards from any Indian bank, and debit cards from ICICI, Kotak, Citibank and Canara" : undefined} />
                      <Input label="Phone number" value={phone} onChange={e => setPhone(e.target.value)} inputMode="tel" autoComplete="tel" description="Banks need it for repeated charges" />
                    </>
                  )}
                  <Problem error={quote.error ?? error} />
                  <div className="formEnd">
                    <Button type="button" variant="ghost" onClick={hide}>Cancel</Button>
                    <Button type="submit" variant="secondary" loading={busy} disabled={!priced || costs > BANK_LIMIT || (!fits && phone.replace(/\D/g, "").length < 10)}>{fits ? "Save" : "Approve With the Bank"}</Button>
                  </div>
                  {fits ? null : <Agree />}
                </form>
              </li>
            ) : null}
          </Rows>
        )}
      </Loaded>
      <Ask open={stopping.open} onClose={stopping.close} title="Stop adding money every month?" description="What is in your balance stays there. Turning it on again needs a new approval from your bank." action="Stop" danger done="Auto top-up is off"
        onSubmit={() => api("/v1/auto-topup", "DELETE").then(() => { setOpen(false); auto.reload(); })} />
    </Section>
  );
}

/** A top-up that was started in the CLI, finished here, because money needs a bank or a card. Paid, it is an invoice. */
export function FinishTopUp({ id }: { id: string }) {
  const start = useLoad<any>(`/v1/topups/${id}`);
  const { act, busy, error } = useAct();
  const [done, setDone] = useState(false);
  const paid = start.data?.paid;
  const price = start.data ? paidIn(start.data.topup.paid_minor, start.data.topup.currency) : "";
  return (
    <Page title={paid && !done ? "Invoice" : "Add Money"} parent={{ label: "Home", href: "/" }} actions={paid && !done ? <Print /> : undefined}>
      <Loaded load={start}>
        {s =>
          done ? (
            <Arrived added={s.topup.cents} before={null} note={price}>
              <Button variant="primary" onClick={() => setDone(false)}>See the Invoice</Button>
              <span className="muted">You can close this page and go back to where you started.</span>
            </Arrived>
          ) : s.paid ? (
            <Paper stamp={!s.topup.refunded_cents ? "Paid" : s.topup.refunded_cents < s.topup.cents ? "Partly refunded" : "Refunded"} at={s.topup.paid_at ?? s.topup.created_at} name="Invoice">
              <Lines items={[
                ["Silicon Balance", paidIn(s.topup.paid_minor - s.topup.tax_minor, s.topup.currency), `${usd(s.topup.cents)} of credit`],
                // shortcut: a buyer without a GSTIN is not asked for their state, so the invoice can't say which kind of GST it was. Ask for the state when invoices need it.
                s.topup.tax_minor ? [!s.gstin || !s.seller_gstin ? "GST, 18%" : s.gstin.slice(0, 2) === s.seller_gstin.slice(0, 2) ? "CGST 9% + SGST 9%" : "IGST, 18%", paidIn(s.topup.tax_minor, s.topup.currency)] : null,
              ]} total={["Paid", price]} />
              <Facts items={[
                ["Billed to", <>{s.billed_to}{s.gstin ? <div className="muted">GSTIN {s.gstin}</div> : null}</>],
                ["Sold by", <>{s.seller_legal_name || "Team of Silicons"}{s.seller_address ? <div className="muted">{s.seller_address}</div> : null}{s.seller_gstin ? <div className="muted">GSTIN {s.seller_gstin}</div> : null}</>],
                ["Sent back", s.topup.refunded_cents ? paidIn(Math.floor((s.topup.paid_minor * s.topup.refunded_cents) / s.topup.cents), s.topup.currency) : null],
                ["Invoice number", <span className="mono">{s.topup.id}</span>],
                ["Mode", s.topup.mode === "test" ? "Test, pretend money" : null],
              ]} />
              <footer><span>Sold by Team of Silicons</span></footer>
            </Paper>
          ) : !s.razorpay ? (
            // One that waits for its payment comes without Razorpay's part when another owner or admin of the org started it.
            <Alert tone="warning" title={s.topup.status === "failed" ? `This top-up failed${s.topup.failure ? `. ${s.topup.failure}` : ""}` : s.topup.status === "created" && s.topup.rzp_order_id ? "Someone else started this top-up, and only they can finish it" : "This top-up can no longer be paid"}><ButtonLink size="sm" variant="secondary" href="/add-money">Start a New One</ButtonLink></Alert>
          ) : (
            <div className="narrow">
              <Box><Facts items={[["Goes into your balance", usd(s.topup.cents)], ["Tax", s.topup.tax_minor ? paidIn(s.topup.tax_minor, s.topup.currency) : null], ["You pay", <strong>{price}</strong>]]} /></Box>
              <Problem error={error} />
              <Button variant="primary" size="lg" loading={busy} onClick={() => act(async () => { if (!(await finish(s)).paid) throw new Error(unpaid); setDone(true); start.reload(); })}>{`Pay ${price}`}</Button>
              <Agree />
            </div>
          )
        }
      </Loaded>
    </Page>
  );
}

// ---------------------------------------------------------------- budgets

type Holder = { id: string; name?: string | null; uuid?: string; src?: string | null; budget?: any };

export function Budgets({ me }: { me: Me }) {
  const mode = useMode();
  const load = useLoad<any>(manages(me) ? `/v1/budgets?mode=${mode}` : null);
  const asked = useQuery().get("for");
  // Home links to one holder's form. Someone who is not in the list yet can still be given a budget by their id.
  const form = useForm<string>(asked);
  const removing = useForm<any>();
  const { act, busy, error } = useAct();
  const org = !!me.org;
  // An org's owner or admin spends the balance itself, so they are not offered a budget of their own.
  const holders: Holder[] = [...(load.data?.items ?? []), ...(load.data?.without_budget ?? [])]
    .map((b: any) => ({ id: b.holder_id, name: b.holder_name, uuid: b.holder, src: b.holder_pfp, budget: b.amount_cents == null ? undefined : b }));
  const change = (b: any, what: string, said: string) => act(() => api(`/v1/budgets/${encodeURIComponent(b.holder_id)}/${what}`, "POST", { mode }).then(load.reload), said);
  const close = () => {
    form.close();
    if (asked) navigate("/budgets", true);
  };
  // A shared budget is only a limit, so an empty balance stops it whatever is left of it.
  const stopped = load.data && holders.some(h => h.budget?.kind === "shared" && h.budget.status === "active" && h.budget.left_cents > load.data.balance_cents);
  const give = <Button size="sm" variant="primary" onClick={() => form.show("")}>Give a Budget</Button>;
  if (!manages(me)) return <Page title="Budgets"><FromBudget /></Page>;
  return (
    <Page title="Budgets" actions={org && load.data ? give : undefined}>
      <Problem error={error} />
      <Loaded load={load} lines={8}>
        {data => (
          <>
            {stopped ? <Alert tone="warning" title={data.balance_cents ? `Your balance has ${usd(data.balance_cents)}, and shared budgets can’t spend more than that` : "Your balance is empty, so shared budgets can’t spend"}><ButtonLink size="sm" variant="secondary" href="/add-money">Add Money</ButtonLink></Alert> : null}
            {holders.length ? (
              <ul className="cards">
                {holders.map(h => <BudgetCard key={h.uuid} holder={h} busy={busy} onEdit={() => form.show(h.id)} onRemove={() => removing.show(h.budget)} change={change} />)}
              </ul>
            ) : (
              <EmptyState icon={<Bot size={16} />} title={org ? "No budgets yet" : "No Silicons yet"} description={org ? "Give a member a budget by their c:id or si:id." : "A Silicon you are the custodian of shows here, and can spend once it has a budget."} action={org ? undefined : give} />
            )}
            <Limits limits={data.limits} reload={load.reload} />
            {form.on === null ? null : <BudgetForm key={form.turn} holder={holders.find(h => h.id === form.on) ?? { id: form.on }} others={holders} open={form.open} org={org} onClose={close} reload={load.reload} />}
          </>
        )}
      </Loaded>
      <Ask open={removing.open} onClose={removing.close} title={`Remove ${removing.on?.holder_name || removing.on?.holder_id}’s budget?`} description={`They can no longer spend, and their subscriptions stop renewing.${removing.on?.held_cents ? ` ${usd(removing.on.held_cents)} returns to your balance.` : ""}`} action="Remove Budget" danger done="Budget removed"
        onSubmit={() => api(`/v1/budgets/${encodeURIComponent(removing.on.holder_id)}/remove`, "POST", { mode }).then(load.reload)} />
    </Page>
  );
}

function BudgetCard({ holder: h, busy, onEdit, onRemove, change }: { holder: Holder; busy: boolean; onEdit: () => void; onRemove: () => void; change: (b: any, what: string, said: string) => void }) {
  const b = h.budget, name = h.name || h.id;
  const off = b && (b.frozen || b.status !== "active");
  // How it works in one quiet line; most budgets have no limits, so most are short.
  const terms = !b ? "" : words([
    b.kind === "set_aside" ? "set aside" : "shared", b.cadence === "monthly" ? "every month" : "once",
    b.max_payment_cents != null ? `at most ${usd(b.max_payment_cents)} per payment` : null, b.approval_above_cents != null ? `asks you above ${usd(b.approval_above_cents)}` : null,
  ].filter(Boolean).join(", ")) + (b.scope && b.scope !== "everywhere" ? `. ${b.scope === "only" ? "Only" : "Everywhere except"} ${b.scope_apps.join(", ")}` : "");
  return (
    <li>
      <article className={off ? "card budgetCard off" : "card budgetCard"} aria-label={name}>
        <CardHead face={<Face id={h.id} uuid={h.uuid} name={name} src={h.src} large />} name={name} id={h.id}>{off ? <Status value={b.frozen ? "frozen" : b.status} /> : null}</CardHead>
        <span className="cardMoney">
          {b ? (
            <>
              <span><b>{usd(b.left_cents)}</b> left of {usd(b.amount_cents)}</span>
              <Bar value={b.left_cents} max={b.amount_cents} label={`${usd(b.left_cents)} left of ${usd(b.amount_cents)}`} />
              <span className="terms">{terms}</span>
            </>
          ) : "No budget yet"}
        </span>
        <div className="budgetEnd">
          <Button size="sm" variant="secondary" aria-label={b ? `Change ${name}’s budget` : `Give ${name} a budget`} onClick={onEdit}>{b ? "Change" : "Give a Budget"}</Button>
          {b ? (
            <DropdownMenuRoot>
              <DropdownMenuTrigger asChild><Button className="more" size="sm" variant="secondary" loading={busy} aria-label={`More for ${name}`}><Ellipsis size={16} /></Button></DropdownMenuTrigger>
              <DropdownMenuContent>
                {b.status === "paused"
                  ? <DropdownMenuItem icon={<Play size={16} />} onSelect={() => change(b, "resume", `${name} can spend again`)}>Resume</DropdownMenuItem>
                  : <DropdownMenuItem icon={<Pause size={16} />} onSelect={() => change(b, "pause", `${name} can’t spend until you resume it`)}>Pause</DropdownMenuItem>}
                {b.kind === "set_aside" && b.held_cents > 0 ? <DropdownMenuItem icon={<Undo2 size={16} />} onSelect={() => change(b, "take-back", `${usd(b.held_cents)} is back in your balance`)}>Take Back {usd(b.held_cents)}</DropdownMenuItem> : null}
                <DropdownMenuSeparator />
                <DropdownMenuItem icon={<Trash2 size={16} />} destructive onSelect={() => afterMenu(onRemove)}>Remove Budget</DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenuRoot>
          ) : null}
        </div>
      </article>
    </li>
  );
}

const noLimit = (dollars: number | null) => (cents(dollars) === 0 ? "More than $0, or empty for no limit" : undefined);

/** Giving a budget reads as the sentence it means, and the sentence changes with every choice under it. */
function BudgetForm({ holder: h, others, open, org, onClose, reload }: { holder: Holder; others: Holder[]; open: boolean; org: boolean; onClose: () => void; reload: () => void }) {
  const mode = useMode();
  const b = h.budget;
  // Without an id the form asks for one: an org member who has never signed in here is not in the list yet.
  const pick = h.id === "";
  const [typed, setTyped] = useState("");
  const id = pick ? typed.trim().toLowerCase() : h.id;
  const name = h.name || id || "They";
  const has = pick ? others.find(o => o.id === id)?.budget : null;
  const limit = (value?: number | null) => (value != null ? value / 100 : null);
  const [dollars, setDollars] = useState<number | null>(b ? b.amount_cents / 100 : 25);
  const [kind, setKind] = useState<string>(b?.kind ?? "shared");
  const [cadence, setCadence] = useState<string>(b?.cadence ?? "once");
  const [max, setMax] = useState(limit(b?.max_payment_cents));
  const [above, setAbove] = useState(limit(b?.approval_above_cents));
  const [scope, setScope] = useState<string>(b?.scope ?? "everywhere");
  const [apps, setApps] = useState<string>((b?.scope_apps ?? []).join(", "));
  const [folded, setFolded] = useState(false);
  const listed = apps.split(",").map(a => a.trim()).filter(Boolean);
  const save = () =>
    api(`/v1/budgets/${encodeURIComponent(id)}`, "PUT", {
      mode, cents: cents(dollars), kind, cadence, max_payment_cents: cents(max), approval_above_cents: cents(above),
      ...(org ? { scope, scope_apps: scope === "everywhere" ? [] : listed } : {}),
    }).then(reload);
  return (
    <Ask open={open} onClose={onClose} title={b ? `Change ${name}’s budget` : pick ? "Give a budget" : `Give ${name} a budget`} action={b ? "Save" : "Give Budget"} done={b ? "Budget changed" : "Budget given"}
      disabled={!cents(dollars) || cents(max) === 0 || cents(above) === 0 || !!has || !/^(si|c):\S+$/.test(id) || (org && scope !== "everywhere" && !listed.length)} onSubmit={save}>
      <div className="sentence">
        {pick ? null : <Face {...h} large />}
        <p aria-live="polite">
          {name} can spend <b>{usd(cents(dollars))}</b> <b>{cadence === "monthly" ? "every month" : "once"}</b>.{" "}
          {kind === "set_aside" ? <>The money <b>leaves your balance</b> and is kept for them.</> : <>The money <b>stays in your balance</b> until it is spent.</>}
          {cadence === "monthly" ? " It fills up again on the 1st." : ""}
        </p>
      </div>
      {pick ? <Input label={org ? "Member" : "Silicon"} value={typed} onChange={e => setTyped(e.target.value)} placeholder={org ? "c:name or si:name…" : "si:name…"} autoComplete="off" spellCheck={false} autoFocus error={has ? `They already have ${usd(has.amount_cents)}. Change it on their card.` : undefined} /> : null}
      <Dollars label="How much" value={dollars} onChange={setDollars} quick={[10, 25, 50, 100]} />
      <div className="choices">
        <span>How often</span>
        <SegmentedControl label="How often" value={cadence} onValueChange={setCadence} options={[{ value: "once", label: "Once" }, { value: "monthly", label: "Every month" }]} />
        <span>The money is</span>
        <SegmentedControl label="The money is" value={kind} onValueChange={setKind} options={[{ value: "shared", label: "Shared" }, { value: "set_aside", label: "Set aside" }]} />
      </div>
      {/* Most budgets have no limits, so they stay folded until one is wanted or already set. */}
      <Accordion defaultOpen={max != null || above != null || scope !== "everywhere" ? 0 : -1} items={[{ title: "More limits", content: (
        // The browser doesn't send unclear text, but it can't point at a field that is folded away.
        <div className="form limits" onInvalidCapture={e => setFolded(!(e.target as HTMLElement).checkVisibility({ visibilityProperty: true }))} onFocus={() => setFolded(false)}>
          <Dollars label="Most per payment" value={max} onChange={setMax} quick={[]} description="Empty means no limit" error={noLimit(max)} />
          <Dollars label="Ask me above" value={above} onChange={setAbove} quick={[]} description="A bigger payment waits for your yes" error={noLimit(above)} />
          {org ? <Select label="Where it works" value={scope} onValueChange={setScope} options={[{ value: "everywhere", label: "Every app" }, { value: "only", label: "Only these apps" }, { value: "except", label: "Every app except these" }]} /> : null}
          {org && scope !== "everywhere" ? <Input label="Apps" value={apps} onChange={e => setApps(e.target.value)} description="App ids, separated by commas" /> : null}
        </div>
      ) }]} />
      {folded ? <Alert tone="danger" title="Open “More limits”: an amount there can be read in two ways." /> : null}
    </Ask>
  );
}

function Limits({ limits, reload }: { limits: any; reload: () => void }) {
  const form = useForm<true>();
  // One row says what the limits are; the fields open only to change them.
  const now = [limits.max_payment_cents != null ? `at most ${usd(limits.max_payment_cents)} per payment` : null, limits.approval_above_cents != null ? `asks you above ${usd(limits.approval_above_cents)}` : null, limits.allow_passing ? "Silicons can pass budget to each other" : null].filter(Boolean).join(", ");
  return (
    <>
      <Rows><Row icon={<ShieldCheck size={16} />} title="Limits for everyone" detail={now ? words(now) : "None"} end={<Button variant="secondary" size="sm" onClick={() => form.show(true)}>Change</Button>} /></Rows>
      <LimitsForm key={form.turn} limits={limits} open={form.open} onClose={form.close} reload={reload} />
    </>
  );
}
function LimitsForm({ limits, open, onClose, reload }: { limits: any; open: boolean; onClose: () => void; reload: () => void }) {
  const mode = useMode();
  const [max, setMax] = useState<number | null>(limits.max_payment_cents != null ? limits.max_payment_cents / 100 : null);
  const [above, setAbove] = useState<number | null>(limits.approval_above_cents != null ? limits.approval_above_cents / 100 : null);
  const [passing, setPassing] = useState<boolean>(limits.allow_passing);
  return (
    <Ask open={open} onClose={onClose} title="Limits for everyone" description="A budget can have its own instead. They never limit you." action="Save" done="Limits saved" disabled={cents(max) === 0 || cents(above) === 0}
      onSubmit={() => api("/v1/limits", "PATCH", { mode, max_payment_cents: cents(max), approval_above_cents: cents(above), allow_passing: passing }).then(reload)}>
      <div className="form limits">
        <Dollars label="Most per payment" value={max} onChange={setMax} quick={[]} description="Empty means no limit" error={noLimit(max)} />
        <Dollars label="Ask me above" value={above} onChange={setAbove} quick={[]} description="A bigger payment waits for your yes" error={noLimit(above)} />
        <div className="between"><span>Silicons can pass budget to each other</span><Switch checked={passing} onCheckedChange={setPassing} aria-label="Silicons can pass budget to each other" /></div>
      </div>
    </Ask>
  );
}

// ---------------------------------------------------------------- requests

const ANSWERS: Record<string, string> = { buy: "Bought for them", approve: "Approved", give: "Given as budget", decline: "Declined" };

export function Requests({ me }: { me: Me }) {
  const mode = useMode();
  const load = useLoad<{ items: any[] }>(`/v1/requests?mode=${mode}&limit=200`);
  const answers = manages(me);
  const budgets = useLoad<any>(answers ? `/v1/budgets?mode=${mode}` : null);
  const reload = () => (load.reload(), budgets.reload());
  const holders = [...(budgets.data?.items ?? []), ...(budgets.data?.without_budget ?? [])];
  return (
    <Page title="Requests">
      <Loaded load={answers && load.data ? { ...budgets, data: budgets.data && load.data } : load} lines={8}>
        {({ items }) => {
          const open = items.filter((r: any) => r.status === "open");
          const rest = items.filter((r: any) => r.status !== "open");
          return (
            <>
              {open.length ? (
                <ul className="asks">
                  {open.map((r: any) => <Asked key={r.id} r={r} holder={holders.find(h => h.holder === r.silicon)} balance={answers ? budgets.data.balance_cents : null} reload={reload} />)}
                </ul>
              ) : (
                <EmptyState icon={<Inbox size={16} />} title={items.length ? "Nothing is waiting" : "No requests yet"} description={answers ? `When one of your Silicons asks for money you are told by Silicon Ting, and it waits here.` : "Ask for money on Home, and the answer shows here."} action={answers ? undefined : <ButtonLink href="/" variant="secondary">Go to Home</ButtonLink>} />
              )}
              {rest.length ? (
                <Section title="Answered">
                  <Rows>
                    {rest.map((r: any) => (
                      <Row key={r.id} lead={<Face id={r.silicon_id} uuid={r.silicon} />} title={`${r.checkout?.name ?? "Money"}, ${usd(r.cents)}`} detail={`${r.silicon_id === me.account.id ? "" : `${r.silicon_id} · `}${day(r.answered_at ?? r.created_at)}${r.answer_note ? ` · “${r.answer_note}”` : ""}`}
                        end={<Status value={r.status} label={r.answer === "buy" && !answers ? "Bought for you" : ANSWERS[r.answer]} />} />
                    ))}
                  </Rows>
                </Section>
              ) : null}
            </>
          );
        }}
      </Loaded>
    </Page>
  );
}

/** One request, and every way to answer it. `balance` is what the answers can be paid from; without it this person only waits. */
function Asked({ r, holder, balance, reload }: { r: any; holder?: any; balance: number | null; reload: () => void }) {
  const { act, busy, error } = useAct();
  const giving = useForm<true>();
  const declining = useForm<true>();
  const [dollars, setDollars] = useState<number | null>(r.cents / 100);
  const [aside, setAside] = useState(false);
  const [note, setNote] = useState("");
  // Answered, it stays closed until the list knows it too.
  const [answered, setAnswered] = useState(false);
  const name = holder?.holder_name || r.silicon_id;
  const buying = !!r.checkout_id;
  const gone = buying && r.checkout?.status !== "open"; // paid some other way meanwhile, or closed by the app
  const send = (body: object) => api(`/v1/requests/${r.id}/answer`, "POST", body).then(() => { setAnswered(true); reload(); });
  const has = holder?.amount_cents != null;
  const kept = has && holder.kind === "set_aside"; // such a budget stays set aside, so there is nothing to choose
  const off = has && (holder.frozen ? "frozen" : holder.status !== "active" ? holder.status : null);
  const listed = has && holder.scope_apps?.includes(r.checkout?.app_id);
  // Why their own budget can't pay for it, when it can't.
  const why = !has ? `${name} has no budget` : off ? `${name}’s budget is ${off}` : (holder.scope === "only" && !listed) || (holder.scope === "except" && listed) ? `${name}’s budget can’t be spent in ${r.checkout?.seller_name ?? r.checkout?.app_id}`
    : holder.left_cents < r.cents ? `${name}’s budget has only ${usd(holder.left_cents)} left` : null;
  const covered = !why && (kept || (balance ?? 0) >= r.cents);
  const short = buying && !covered && (balance ?? 0) < r.cents ? r.cents - (balance ?? 0) : 0;
  const buy = () => act(() => send({ answer: "buy" }), `Bought for ${name} from your balance`);
  // Approve does what works: their own budget when it is enough, the balance when it isn't. The line beside it says which.
  const yes = !buying ? () => act(() => send({ answer: "give", cents: r.cents }), `${name} got ${usd(r.cents)}`) : covered ? () => act(() => send({ answer: "approve" }), `Approved, and paid from ${name}’s budget`) : buy;
  const means = gone ? (r.checkout?.status === "paid" ? "This is already paid" : "The app has closed this checkout")
    : !buying ? (has ? `${name}’s budget goes from ${usd(holder.amount_cents)} to ${usd(holder.amount_cents + r.cents)}${holder.cadence === "monthly" ? " a month" : ""}${off ? `, but it is ${off}` : ""}` : `${name} gets a budget of ${usd(r.cents)}`)
    : covered ? `Paid from ${name}’s budget, which has ${usd(holder.left_cents)} left`
    : short ? `Your balance is ${usd(short)} short of this`
    : `Paid from your balance: ${why}`;
  return (
    <li className="box ask">
      <Face id={r.silicon_id} uuid={r.silicon} name={holder?.holder_name} src={holder?.holder_pfp} large />
      <div className="askWords">
        <div className="between askTop">
          <div>
            <span className="soft">{balance === null ? "You asked for" : `${name} asks for`}</span>
            <h2>{r.checkout?.name ?? "More money"}</h2>
          </div>
          <span className="askPrice"><strong>{usd(r.cents)}</strong>{r.checkout?.period ? ` a ${r.checkout.period}` : ""}</span>
        </div>
        {r.note ? <p className="quote">“{r.note}”</p> : null}
        <span className="muted">{r.checkout ? `${r.checkout.kind === "subscription" ? "Subscription" : "One payment"} in ${r.checkout.seller_name ?? r.checkout.app_id} · ` : ""}Asked {time(r.created_at)} · Closes {until(r.expires_at)}</span>
        <Problem error={error} />
        {balance === null ? <span><Status value="open" label={gone ? means : "Waiting for an answer"} /></span> : null}
      </div>
      {balance === null ? null : (
        <div className="askEnd">
          <span className="soft">{means}</span>
          <div className="row tight">
            {/* Only what can work is offered: when the budget has enough, a limit stopped them, and more budget doesn't lift it. */}
            {gone ? null : buying && covered ? ((balance ?? 0) >= r.cents ? <Button size="sm" variant="ghost" disabled={busy || answered} onClick={() => void buy()}>Use Your Balance</Button> : null) : <Button size="sm" variant="ghost" disabled={busy || answered} onClick={() => giving.show(true)}>{buying ? "Give as Budget" : "Another Amount"}</Button>}
            <Button size="sm" variant={gone ? "secondary" : "ghost"} disabled={busy || answered} onClick={() => declining.show(true)}>Decline</Button>
            {gone ? null : short ? <ButtonLink size="sm" variant="secondary" href={`/add-money?amount=${Math.ceil(short / 100)}`}>Add Money</ButtonLink> : <Button size="sm" variant="secondary" loading={busy} disabled={answered} onClick={yes}>Approve</Button>}
          </div>
        </div>
      )}
      <Ask open={giving.open} onClose={giving.close} title={`Give ${name} the money`} description={`It ${kept ? "leaves your balance and " : ""}is added to their budget${holder?.cadence === "monthly" ? " every month" : ""}.`} action="Give Budget" done={`${name} got ${usd(cents(dollars))}`} disabled={!cents(dollars)}
        onSubmit={() => send({ answer: "give", cents: cents(dollars), ...(aside ? { kind: "set_aside" } : {}) })}>
        <Dollars label="How much" value={dollars} onChange={setDollars} />
        {kept ? null : <div className="between"><span>Set aside<span className="muted block">It leaves your balance and is kept for them</span></span><Switch checked={aside} onCheckedChange={setAside} aria-label="Set aside" /></div>}
      </Ask>
      <Ask open={declining.open} onClose={declining.close} title={`Decline ${name}’s request?`} action="Decline" danger done="Request declined"
        onSubmit={() => send({ answer: "decline", note })}>
        <Textarea label="Reason, if you want to give one" value={note} onChange={e => setNote(e.target.value)} description="They are told through Silicon Ting" />
      </Ask>
    </li>
  );
}

// ---------------------------------------------------------------- subscriptions and payments

const GRACE = 3 * 86_400;

export function Subscriptions({ me }: { me: Me }) {
  const mode = useMode();
  const load = useLoad<{ items: any[] }>(`/v1/subscriptions?mode=${mode}&limit=500`);
  const ending = useForm<any>();
  // A near day is said both ways; a far one is only its date.
  const on = (at: number) => (at - Date.now() / 1000 < 10 * 86_400 ? `${until(at)}, ${day(at)}` : day(at));
  const row = (s: any) => {
    const late = s.status === "past_due", over = s.status === "cancelled";
    const when = over ? `Ended ${day(s.cancelled_at)}` : late ? `Needs ${usd(s.cents)} in the ${s.via_budget ? "budget" : "balance"}, or it ends on ${day((s.past_due_since ?? s.period_end) + GRACE)}`
      : `${s.cancel_at_period_end ? "Ends" : "Renews"} ${on(s.period_end)}${s.renews_from_card_or_upi ? ", from the balance, then your card or UPI" : ""}`;
    return (
      <Row key={s.id} wideEnd lead={<Bought app={s.app_id} seller={s.seller_name} />} title={s.name} detail={<><span className="block">{s.seller_name ?? s.app_id}{s.subscriber_id === me.account.id ? "" : ` · ${s.subscriber_id}`}</span>{when}</>}
        amount={<>{usd(s.cents)}<span className="muted"> a {s.period}</span></>}
        end={over ? undefined : (
          <>
            {late ? <ButtonLink size="sm" variant="secondary" href={!manages(me) ? "/" : s.via_budget ? `/budgets?for=${encodeURIComponent(s.subscriber_id)}` : "/add-money"}>{!manages(me) ? "Ask for Money" : s.via_budget ? "Change Budget" : "Add Money"}</ButtonLink> : null}
            {s.cancel_at_period_end && !late ? <Status value="cancelling" label="Cancelled" /> : <Button size="sm" variant="secondary" aria-label={`Cancel ${s.name}`} onClick={() => ending.show(s)}>Cancel</Button>}
          </>
        )} />
    );
  };
  const costs = (items: any[], period: string) => items.filter(s => s.period === period && !s.cancel_at_period_end).reduce((sum, s) => sum + s.cents, 0);
  return (
    <Page title="Subscriptions">
      <Loaded load={load} lines={8}>
        {({ items }) => {
          const late = items.filter(s => s.status === "past_due"), active = items.filter(s => s.status === "active"), over = items.filter(s => s.status === "cancelled");
          const total = ["month", "year"].filter(period => costs(active, period)).map(period => `${usd(costs(active, period))} a ${period}`).join(" and ");
          if (!items.length) return <EmptyState icon={<Repeat size={16} />} title="No subscriptions yet" description="What you or your Silicons subscribe to in an app shows here." />;
          return (
            <>
              {late.length ? <Section title="Could Not Renew" description="It is tried again for 3 days, and then it ends."><Rows>{late.map(row)}</Rows></Section> : null}
              {active.length ? <Section title="Active" actions={total ? <span className="soft">{total}</span> : undefined}><Rows>{active.map(row)}</Rows></Section> : null}
              {over.length ? <Section title="Ended"><Rows>{over.map(row)}</Rows></Section> : null}
            </>
          );
        }}
      </Loaded>
      <Ask open={ending.open} onClose={ending.close} title={`Cancel ${ending.on?.name}?`} description={ending.on?.status === "past_due" ? "It ends now, and won’t renew." : `It stays active until ${day(ending.on?.period_end)}, which is already paid for. There is no refund, and it won’t renew.`} action="End Subscription" keep="Keep It" danger done="It will not renew"
        onSubmit={() => api(`/v1/subscriptions/${ending.on.id}/cancel`, "POST").then(load.reload)} />
    </Page>
  );
}

const MONTH = new Intl.DateTimeFormat("en", { month: "long", year: "numeric" });
const SHORT = new Intl.DateTimeFormat("en", { day: "numeric", month: "short" });

export function Payments({ me }: { me: Me }) {
  const mode = useMode();
  // shortcut: the newest 500, which is all the server gives at once; page through them once someone has more.
  const load = useLoad<{ items: any[] }>(`/v1/payments?mode=${mode}&limit=500`);
  const mine = me.account.id;
  return (
    <Page title="Payments">
      <Loaded load={load} lines={8}>
        {({ items }) => {
          if (!items.length) return <EmptyState icon={<ReceiptText size={16} />} title="No payments yet" description="What you or your Silicons buy in an app shows here, with a receipt." />;
          const months = new Map<string, any[]>();
          for (const p of items) months.set(MONTH.format(p.created_at * 1000), [...(months.get(MONTH.format(p.created_at * 1000)) ?? []), p]);
          return [...months].map(([month, bought]) => (
            <Section key={month} title={month} actions={<span className="soft">{usd(bought.reduce((sum, p) => sum + p.cents - p.refunded_cents, 0))} spent</span>}>
              <Rows>
                {bought.map(p => (
                  <Row key={p.id} href={`/payments/${p.id}`} lead={<Bought app={p.app_id} seller={p.seller_name} />} title={p.description}
                    detail={<>{p.seller_name ?? p.app_id}{p.buyer_id === mine ? "" : ` · ${p.buyer_id}`}{p.refunded_cents ? <span className="up"> · {p.refunded_cents < p.cents ? `${usd(p.refunded_cents)} refunded` : "Refunded"}</span> : null}</>}
                    amount={<span className="spent">{usd(p.cents)}<span className="muted">{SHORT.format(p.created_at * 1000)}</span></span>} />
                ))}
              </Rows>
            </Section>
          ));
        }}
      </Loaded>
    </Page>
  );
}

const Print = () => <Button size="sm" variant="secondary" onClick={() => window.print()}><Printer size={16} /> Print</Button>;

/** A receipt or an invoice. It is the only thing on the page that prints. */
const Paper = ({ name, at, stamp, children }: { name: string; at: number; stamp: string; children: ReactNode }) => (
  <article className="paper" aria-label={name}>
    <header>
      <svg className="paperMark" viewBox="0 0 24 11" aria-hidden="true"><rect width="24" height="11" rx="2" /></svg>
      <strong>Team of Silicons</strong>
      <span className="soft">{day(at)}, {CLOCK.format(at * 1000)}</span>
      <Status value={stamp.toLowerCase().replace(" ", "_")} label={stamp} />
    </header>
    {children}
  </article>
);
const CLOCK = new Intl.DateTimeFormat("en", { hour: "numeric", minute: "2-digit" });

/** What was paid for, with its price, and what it adds up to. */
const Lines = ({ items, total }: { items: ([string, string, ReactNode?] | null)[]; total: [string, string] }) => (
  <dl className="lines">
    {items.map((line, i) => (line ? <div key={i}><dt>{line[0]}{line[2] ? <span className="muted block">{line[2]}</span> : null}</dt><dd>{line[1]}</dd></div> : null))}
    <div className="sumLine"><dt>{total[0]}</dt><dd>{total[1]}</dd></div>
  </dl>
);

const KINDS: Record<string, string> = { one_time: "One payment", subscription: "First payment of a subscription", renewal: "Renewal", org_fund: "From the org’s money in the app" };

export function PaymentPage({ id }: { id: string }) {
  const load = useLoad<any>(`/v1/payments/${id}`);
  return (
    <Page title="Receipt" parent={{ label: "Payments", href: "/payments" }} actions={load.data ? <Print /> : undefined}>
      <Loaded load={load} lines={8}>
        {({ payment: p, receipt, refunds }) => (
          <>
            <Paper name="Receipt" at={p.created_at} stamp={p.status === "paid" ? "Paid" : p.status === "refunded" ? "Refunded" : "Partly refunded"}>
              <Lines items={[
                [p.description, usd(p.cents), `${receipt.for} · ${KINDS[p.kind] ?? words(p.kind)}`],
                ...refunds.map((r: any): [string, string, ReactNode] => [`Refunded ${day(r.created_at)}`, `−${usd(r.cents)}`, r.reason]),
              ]} total={[refunds.length ? "After refunds" : "Total", usd(p.cents - p.refunded_cents)]} />
              <Facts items={[
                ["Paid by", <span className="mono">{p.buyer_id}</span>],
                ["Receipt number", <span className="mono">{p.id}</span>],
                ["Mode", p.mode === "test" ? "Test, pretend money" : null],
              ]} />
              <footer><span>Sold by Team of Silicons</span><span>Paid with your Silicon Balance</span></footer>
            </Paper>
            {p.status === "refunded" ? null : <Rows><Row icon={<Undo2 size={16} />} title="Want your money back?" detail={receipt.refund_note} /></Rows>}
          </>
        )}
      </Loaded>
    </Page>
  );
}

// ---------------------------------------------------------------- history

export function History({ me }: { me: Me }) {
  const mode = useMode();
  return <Page title="History"><Entries key={mode} mode={mode} mine={me.account.id} /></Page>;
}
function Entries({ mode, mine }: { mode: string; mine: string }) {
  const [items, setItems] = useState<any[]>([]);
  const [before, setBefore] = useState<number | null>(null);
  const load = useLoad<{ items: any[] }>(`/v1/history?mode=${mode}&limit=50${before ? `&before=${before}` : ""}`);
  useEffect(() => { if (load.data) setItems(had => [...had.filter(h => !load.data!.items.some(n => n.id === h.id)), ...load.data!.items]); }, [load.data]);
  if (!items.length && !load.data?.items.length) return <Loaded load={load} lines={8}>{() => <Activity items={[]} empty={{ title: "Nothing yet", description: "Everything that happens to the money shows here, and none of it is ever changed or deleted." }} />}</Loaded>;
  return (
    <>
      <Activity items={items} me={mine} empty={{ title: "", description: "" }} />
      <Problem error={load.error} />
      {(before && !load.data) || load.data?.items.length === 50 ? <div className="row center"><Button variant="secondary" loading={load.loading} onClick={() => (load.error ? load.reload() : setBefore(items[items.length - 1].id))}>Show Older</Button></div> : null}
    </>
  );
}

// ---------------------------------------------------------------- orgs

const AXIS = { 7: new Intl.DateTimeFormat("en-US", { month: "short" }), 10: new Intl.DateTimeFormat("en-US", { month: "short", day: "numeric" }) };
/** A bar for every day, the ones without spending too; a year is read by month. */
function spentBy(days: number, by_day: { day: string; cents: number }[]) {
  const cut = days > 90 ? 7 : 10; // YYYY-MM or YYYY-MM-DD
  const spent = new Map<string, number>();
  for (let back = days; back >= 0; back--) spent.set(new Date(Date.now() - back * 86_400_000).toISOString().slice(0, cut), 0);
  for (const d of by_day) spent.set(d.day.slice(0, cut), (spent.get(d.day.slice(0, cut)) ?? 0) + d.cents);
  return [...spent].map(([key, cents]) => ({ key, label: cut === 7 ? MONTH.format(new Date(`${key}-15`)) : day(Date.parse(`${key}T12:00`) / 1000), axisLabel: AXIS[cut].format(new Date(cut === 7 ? `${key}-15` : `${key}T12:00`)), value: cents }));
}

export function Org({ me }: { me: Me }) {
  if (!me.org?.admin) return <Page title="Organization"><Alert tone="info" title="Only an org’s owners and admins see this page" /></Page>;
  return <Admin name={me.org.name} />;
}
function Admin({ name }: { name: string }) {
  const members = useLoad<{ items: any[] }>("/v1/org/members");
  return <Page title={name}><Spending members={members.data?.items ?? []} /><Members load={members} /><AppMoney /><Gstin /></Page>;
}

function Spending({ members }: { members: any[] }) {
  const mode = useMode();
  const [days, setDays] = useState("30");
  const load = useLoad<any>(`/v1/org/spending?mode=${mode}&days=${days}`);
  const sum = (items: any[], what: "cents" | "payments") => items.reduce((all, item) => all + item[what], 0);
  const shares = (title: string, items: any[], row: (item: any) => { lead: ReactNode; name?: string }) => (
    <Section title={title}>
      <Rows>
        {items.map(item => {
          const { lead, name } = row(item);
          return <Row key={item.key} lead={lead} title={name || item.label} detail={<><Bar value={item.cents} max={items[0].cents} label={`${usd(item.cents)} of ${usd(items[0].cents)}`} />{item.payments} {item.payments === 1 ? "payment" : "payments"}</>} amount={usd(item.cents)} />;
        })}
      </Rows>
    </Section>
  );
  return (
    <>
      <Section title="Spending" actions={<SegmentedControl label="Period" size="xs" value={days} onValueChange={setDays} options={[{ value: "7", label: "7 days" }, { value: "30", label: "30 days" }, { value: "90", label: "90 days" }, { value: "365", label: "12 months" }]} />}>
        <Loaded load={load} lines={8}>
          {s => s.by_day.length ? (
            <div className="spending">
              <Stats>
                <Stat label="Spent" value={usd(sum(s.by_member, "cents"))} />
                <Stat label="Payments" value={sum(s.by_member, "payments")} />
                <Stat label="Members who spent" value={s.by_member.length} />
                <Stat label="Apps paid" value={s.by_app.length} />
              </Stats>
              <Box><BarChart label={days === "365" ? "Spending by month" : "Spending by day"} period={days === "365" ? "Last 12 months" : `Last ${days} days`} averageLabel={days === "365" ? "Monthly average" : "Daily average"} showAverage={false} data={spentBy(Number(days), s.by_day)} formatValue={usd} /></Box>
            </div>
          ) : <EmptyState icon={<ReceiptText size={16} />} title="No spending" description="Nothing was bought in this period." />}
        </Loaded>
      </Section>
      {load.data?.by_day.length ? (
        <div className="two shares">
          {shares("By Member", load.data.by_member, m => {
            const who = members.find(o => o.uuid === m.key);
            return { lead: <Face id={m.label} uuid={m.key} name={who?.display_name} src={who?.pfp_url} />, name: who?.display_name };
          })}
          {shares("By App", load.data.by_app, a => ({ lead: <Bought app={a.key} /> }))}
        </div>
      ) : null}
    </>
  );
}

function Members({ load }: { load: ReturnType<typeof useLoad<{ items: any[] }>> }) {
  return (
    <Section title="Members" description="Members are managed in Silicon Organizations.">
      <Loaded load={load}>
        {({ items }) => items.length ? (
          <Rows>
            {items.map(m => (
              <Row key={m.uuid} lead={<Face id={m.id} uuid={m.uuid} name={m.display_name} src={m.pfp_url} />} title={m.display_name || m.id} detail={<>{m.display_name ? <span className="mono">{m.id}</span> : null}{m.display_name && (m.owner || m.admin) ? " · " : ""}{m.owner ? "Owner" : m.admin ? "Admin" : ""}</>}
                end={(m.owner || m.admin) && !m.id.startsWith("si:") ? undefined : <ButtonLink size="sm" variant="secondary" href={`/budgets?for=${encodeURIComponent(m.id)}`} aria-label={`${m.display_name || m.id}’s budget`}>Budget</ButtonLink>} />
            ))}
          </Rows>
        ) : <EmptyState title="No members yet" description="Add them in Silicon Organizations." />}
      </Loaded>
    </Section>
  );
}

function AppMoney() {
  const mode = useMode();
  const balance = useLoad<any>(`/v1/balance?mode=${mode}`);
  const form = useForm<true>();
  const [app, setApp] = useState("");
  const [dollars, setDollars] = useState<number | null>(50);
  const { act, busy, error } = useAct();
  return (
    <Section title="Money in Apps" description="An app can hold money for your members, such as usage it bills by the unit. Take back what it has not used at any time." actions={<Button size="sm" variant="secondary" onClick={() => form.show(true)}>Give an App Money</Button>}>
      <Problem error={error} />
      <Loaded load={balance} lines={2}>
        {b => b.app_funds?.length ? (
          <Rows>
            {b.app_funds.map((f: any) => (
              <Row key={f.app_id} icon={<LayoutGrid size={16} />} title={f.app_id} detail="Not used yet" amount={usd(f.cents)}
                end={<Button size="sm" variant="secondary" loading={busy} onClick={() => act(() => api(`/v1/org/app-funds/${encodeURIComponent(f.app_id)}/take-back`, "POST", { mode }).then(balance.reload), "Money is back in the balance")}>Take Back</Button>} />
            ))}
          </Rows>
        ) : <EmptyState icon={<LayoutGrid size={16} />} title="No app has money yet" description="What you give an app can only be spent there." />}
      </Loaded>
      <Ask open={form.open} onClose={form.close} title="Give an app money" description="It leaves the balance and waits with the app, which charges it for what your members use." action="Give Money" done="Money given" disabled={!app.trim() || !cents(dollars)}
        onSubmit={() => api("/v1/org/app-funds", "POST", { app_id: app.trim(), cents: cents(dollars), mode }).then(balance.reload)}>
        <Input label="App id" value={app} onChange={e => setApp(e.target.value)} autoComplete="off" spellCheck={false} />
        <Dollars label="How much" value={dollars} onChange={setDollars} />
      </Ask>
    </Section>
  );
}

function Gstin() {
  // Invoices are only for real money, so the number is kept with the live balance.
  const balance = useLoad<any>("/v1/balance?mode=live");
  const form = useForm<true>();
  const [gstin, setGstin] = useState("");
  const saved = balance.data?.gstin;
  return (
    <Section title="Invoices">
      <Loaded load={balance} lines={2}>
        {() => <Rows><Row icon={<ReceiptText size={16} />} title="GSTIN" detail={saved ? <span className="mono">{saved}</span> : "Shows on the org’s invoices"} end={<Button size="sm" variant="secondary" onClick={() => { setGstin(saved ?? ""); form.show(true); }}>{saved ? "Change" : "Add"}</Button>} /></Rows>}
      </Loaded>
      <Ask open={form.open} onClose={form.close} title="GSTIN" description="It shows on the org’s invoices." action="Save" done="GSTIN saved" disabled={gstin.length !== 15}
        onSubmit={() => api("/v1/org/gstin", "PUT", { gstin }).then(balance.reload)}>
        <Input label="GSTIN" value={gstin} onChange={e => setGstin(e.target.value.trim().toUpperCase())} placeholder="29ABCDE1234F1Z5" autoComplete="off" spellCheck={false} description="15 letters and digits" />
      </Ask>
    </Section>
  );
}
