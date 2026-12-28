// The first page after signing in: how much there is, where it is, what needs an answer, and what comes next.
import { useEffect, useState } from "react";
import { Bot, CalendarClock, CircleAlert, FlaskConical, Inbox, LayoutGrid, Plus, Repeat } from "lucide-react";
import { Alert } from "@teamofsilicons/silicon-ui/alert";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { EmptyState } from "@teamofsilicons/silicon-ui/empty-state";
import { Textarea } from "@teamofsilicons/silicon-ui/textarea";
import { CHANGED, api, cents, day, usd, useLoad, useMode } from "./api";
import type { Me } from "./main";
import { Activity, Ask, Bar, CardHead, Dollars, Face, Hero, Loaded, Mark, Problem, Row, Rows, Section, Status, useAct } from "./ui";

const DAY = 86_400;
/** `in 5 days`, counted in whole days from now. */
export const until = (at: number) => {
  const days = Math.ceil((at - Date.now() / 1000) / DAY);
  return days <= 0 ? "today" : days === 1 ? "tomorrow" : `in ${days} days`;
};

export function Home({ me }: { me: Me }) {
  const mode = useMode();
  const balance = useLoad<any>(`/v1/balance?mode=${mode}`);
  const subscriptions = useLoad<{ items: any[] }>(`/v1/subscriptions?mode=${mode}`);
  const history = useLoad<{ items: any[] }>(`/v1/history?mode=${mode}&limit=6`);
  const renewing = (subscriptions.data?.items ?? []).filter(s => s.status === "active" && !s.cancel_at_period_end).sort((a, b) => a.period_end - b.period_end);
  const refresh = () => (balance.reload(), history.reload());
  const managed = balance.data?.view === "balance";
  return (
    <div className="page">
      <h1 className="srOnly">Home</h1>
      <Loaded load={balance}>{b => (managed ? <TheBalance b={b} me={me} /> : <TheBudget b={b} reload={refresh} />)}</Loaded>
      {managed ? <Needs spendable={balance.data.spendable_cents} subscriptions={subscriptions.data?.items ?? []} renewing={renewing} /> : null}
      {managed ? <Introduction empty={!balance.data.total_cents} /> : null}
      {managed ? <Places b={balance.data} reload={refresh} /> : null}
      {managed ? <Silicons me={me} /> : null}
      <Coming renewing={renewing} managed={managed} />
      <Section title="Latest" see="/history">
        <Loaded load={history}>{h => <Activity nested me={me.account.id} items={h.items} empty={{ title: "Nothing yet", description: "Money you add, spend or give a Silicon shows here." }} />}</Loaded>
      </Section>
    </div>
  );
}

function TheBalance({ b, me }: { b: any; me: Me }) {
  return (
    <>
      {b.frozen ? <Alert tone="danger" title="This balance is frozen">Team of Silicons has paused spending from it. Nothing is lost. Write to payments@teamofsilicons.com to sort it out.</Alert> : null}
      <Hero
        purse
        label={me.org ? `${me.org.name}${me.org.name.endsWith("s") ? "’" : "’s"} Silicon Balance` : "Your Silicon Balance"}
        cents={b.spendable_cents}
        note="Pays across Team of Silicons apps"
        actions={<ButtonLink href="/add-money" variant="primary">Add Money</ButtonLink>}
      />
    </>
  );
}

/** A Silicon, or an org's member, spends from a budget on somebody else's balance. */
function TheBudget({ b, reload }: { b: any; reload: () => void }) {
  const mode = useMode();
  const [asking, setAsking] = useState(false);
  const [dollars, setDollars] = useState<number | null>(20);
  const [note, setNote] = useState("");
  const from = b.pays_from?.name ?? b.pays_from?.custodian ?? "your custodian";
  return (
    <>
      <Hero
        purse
        label="You can spend"
        cents={b.spendable_cents}
        note={`From ${from}’s Silicon Balance`}
        actions={b.budget ? <Button variant="primary" onClick={() => setAsking(true)}>Ask for More</Button> : undefined}
        facts={b.budget ? [
          ["Budget", `${usd(b.budget.amount_cents)} ${b.budget.cadence === "monthly" ? "every month" : "once"}`],
          b.limits?.max_payment_cents != null ? ["Most per payment", usd(b.limits.max_payment_cents)] : null,
          b.limits?.approval_above_cents != null ? ["Needs approval above", usd(b.limits.approval_above_cents)] : null,
        ] : []}
      />
      {b.budget ? null : <EmptyState icon={<Inbox size={16} />} title="No budget yet" description={`${from} has not given you a budget. Ask for one and say what it is for.`} action={<Button variant="primary" onClick={() => setAsking(true)}>Ask for Money</Button>} />}
      <Ask open={asking} onClose={() => setAsking(false)} title="Ask for money" description={`${from} is told by Silicon Ting. A request that is not answered in 2 weeks closes.`} action="Send Request" done="Request sent"
        disabled={!cents(dollars)} onSubmit={() => api("/v1/requests", "POST", { kind: "money", cents: cents(dollars), note, mode }).then(reload)}>
        <Dollars label="How much" value={dollars} onChange={setDollars} />
        <Textarea label="What it is for" value={note} onChange={e => setNote(e.target.value)} />
      </Ask>
    </>
  );
}

/** What waits for a decision, or soon will: it is only here when there is something. */
function Needs({ spendable, subscriptions, renewing }: { spendable: number; subscriptions: any[]; renewing: any[] }) {
  const mode = useMode();
  const open = useLoad<{ items: any[] }>(`/v1/requests?mode=${mode}&status=open`);
  const budgets = useLoad<any>(`/v1/budgets?mode=${mode}`);
  const requests = open.data?.items ?? [];
  const nameOf = (r: any) => [...(budgets.data?.items ?? []), ...(budgets.data?.without_budget ?? [])].find(h => h.holder === r.silicon)?.holder_name || r.silicon_id;
  const overdue = subscriptions.filter(s => s.status === "past_due");
  // The renewals of the next week that this balance pays, against what is in it.
  const soon = renewing.filter(s => !s.via_budget && !s.renews_from_card_or_upi && s.period_end < Date.now() / 1000 + 7 * DAY);
  const due = soon.reduce((sum, s) => sum + s.cents, 0);
  if (open.loading || budgets.loading || (!requests.length && !overdue.length && due <= spendable)) return null;
  return (
    <Section title="Needs You" see={requests.length > 3 ? "/requests" : undefined}>
      <Rows>
        {overdue.map(s => (
          <Row key={s.id} icon={<CircleAlert size={16} />} tone="danger" title={`${s.name} could not renew`} detail={`Needs ${usd(s.cents)} in ${s.via_budget ? `${s.subscriber_id}’s budget` : "the balance"}, or it ends on ${day((s.past_due_since ?? s.period_end) + 3 * DAY)}`}
            end={<ButtonLink size="sm" variant="secondary" href={s.via_budget ? `/budgets?for=${encodeURIComponent(s.subscriber_id)}` : "/add-money"}>{s.via_budget ? "Change Budget" : "Add Money"}</ButtonLink>} />
        ))}
        {due > spendable ? (
          <Row icon={<CalendarClock size={16} />} tone="warning" title={`Renewals need ${usd(due - spendable)} more`} detail={`${soon.map(s => s.name).join(", ")}, by ${day(soon[0].period_end)}`}
            end={<ButtonLink size="sm" variant="secondary" href={`/add-money?amount=${Math.ceil((due - spendable) / 100)}`}>Add Money</ButtonLink>} />
        ) : null}
        {requests.slice(0, 3).map(r => (
          <Row key={r.id} lead={<Face id={r.silicon_id} uuid={r.silicon} />} title={`${nameOf(r)} asks for ${r.kind === "money" ? usd(r.cents) : `${r.checkout?.name ?? "a purchase"}, ${usd(r.cents)}`}`} detail={r.note ? `“${r.note}”` : `Closes on ${day(r.expires_at)}`}
            end={<ButtonLink size="sm" variant="secondary" href="/requests">Answer</ButtonLink>} />
        ))}
      </Rows>
    </Section>
  );
}

/** Where the money is, when not all of it is in the balance: whoever holds a part can be asked for it back right here. */
function Places({ b, reload }: { b: any; reload: () => void }) {
  const mode = useMode();
  const { act, busy, error } = useAct();
  if (!b.set_aside.length && !b.app_funds.length) return null;
  const back = (path: string) => act(() => api(path, "POST", { mode }).then(reload), "Money is back in the balance");
  return (
    <Section title="Where Your Money Is" description="Money set aside for a Silicon or given to an app has left the balance, and is still yours: take it back at any time.">
      <Problem error={error} />
      <Rows>
        <Row lead={<span className="rowIcon purse" aria-hidden="true"><Mark /></span>} title="Yours to spend" amount={usd(b.spendable_cents)} />
        {b.set_aside.map((s: any) => (
          <Row key={s.budget_id} wideEnd lead={<Face id={s.holder_id} uuid={s.holder} />} title={`Set aside for ${s.holder_id}`} amount={usd(s.cents)}
            end={<Button size="sm" variant="secondary" loading={busy} onClick={() => back(`/v1/budgets/${encodeURIComponent(s.holder_id)}/take-back`)}>Take Back</Button>} />
        ))}
        {b.app_funds.map((f: any) => (
          <Row key={f.app_id} wideEnd icon={<LayoutGrid size={16} />} title={`Given to ${f.app_id}`} amount={usd(f.cents)}
            end={<Button size="sm" variant="secondary" loading={busy} onClick={() => back(`/v1/org/app-funds/${encodeURIComponent(f.app_id)}/take-back`)}>Take Back</Button>} />
        ))}
      </Rows>
    </Section>
  );
}

function Silicons({ me }: { me: Me }) {
  const mode = useMode();
  const load = useLoad<any>(`/v1/budgets?mode=${mode}`);
  // Money taken back above changes what a card here has left.
  useEffect(() => {
    window.addEventListener(CHANGED, load.reload);
    return () => window.removeEventListener(CHANGED, load.reload);
  }, [load.reload]);
  const holders = load.data ? [...load.data.items, ...load.data.without_budget] : [];
  if (!holders.length) return null;
  return (
    <Section title={me.org ? "Member Budgets" : "Your Silicons"} see="/budgets">
      <ul className="cards">
        {holders.slice(0, 6).map(h => {
          const has = h.amount_cents != null;
          return (
            <li key={h.holder}>
              <a className="card" href={`/budgets?for=${encodeURIComponent(h.holder_id)}`}>
                <CardHead face={<Face id={h.holder_id} uuid={h.holder} name={h.holder_name} src={h.holder_pfp} large />} name={h.holder_name || h.holder_id} id={h.holder_id} />
                <span className="cardMoney">
                  {!has ? "No budget yet" : h.frozen || h.status !== "active" ? <span><Status value={h.frozen ? "frozen" : h.status} /></span> : (
                    <>
                      <span><b>{usd(h.left_cents)}</b> left of {usd(h.amount_cents)}</span>
                      <Bar value={h.left_cents} max={h.amount_cents} label={`${usd(h.left_cents)} left of ${usd(h.amount_cents)}`} />
                    </>
                  )}
                </span>
              </a>
            </li>
          );
        })}
      </ul>
    </Section>
  );
}

function Coming({ renewing, managed }: { renewing: any[]; managed: boolean }) {
  const mode = useMode();
  const auto = useLoad<any>(managed && mode === "live" ? "/v1/auto-topup" : null).data?.auto_topup;
  const topup = auto?.status === "active" && auto.next_at ? auto : null;
  if (!renewing.length && !topup) return null;
  return (
    <Section title="Coming Up" see="/subscriptions">
      <Rows>
        {topup ? <Row icon={<Repeat size={16} />} tone="in" title="Auto top-up" detail={`${until(topup.next_at)}, ${day(topup.next_at)}`} amount={<span className="up">+{usd(topup.cents)}</span>} href="/add-money" /> : null}
        {renewing.slice(0, 3).map(s => <Row key={s.id} icon={<Repeat size={16} />} title={`${s.name} renews ${until(s.period_end)}`} detail={`${s.seller_name ?? s.app_id}, from ${s.via_budget ? `${s.subscriber_id}’s budget` : "the balance"}, ${day(s.period_end)}`} amount={usd(s.cents)} />)}
      </Rows>
    </Section>
  );
}

const SEEN = "silicon-payments:introduction";
/** What this is for, as three things to do, until it is closed. */
function Introduction({ empty }: { empty: boolean }) {
  const [open, setOpen] = useState(() => localStorage.getItem(SEEN) !== "closed");
  if (!open) return null;
  return (
    <Section title={empty ? "Three Ways to Start" : "How It Works"} actions={<Button size="xs" variant="soft" onClick={() => { localStorage.setItem(SEEN, "closed"); setOpen(false); }}>Hide</Button>}>
      <Rows>
        <Row icon={<Plus size={16} />} title="Add money" detail="Once, in your own currency" href="/add-money" />
        <Row icon={<Bot size={16} />} title="Give a Silicon a budget" detail="You choose how much, and can take it back" href="/budgets" />
        <Row icon={<FlaskConical size={16} />} title="Try a purchase" detail="With pretend money, from checkout to receipt" href="/demo" />
      </Rows>
    </Section>
  );
}
