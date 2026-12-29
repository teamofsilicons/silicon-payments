// The pieces every page is made of. All of it is Silicon UI; this file only arranges it.
import { useCallback, useEffect, useMemo, useState, useSyncExternalStore, type CSSProperties, type FormEvent, type KeyboardEvent, type ReactNode, type Ref } from "react";
import { ArrowDownLeft, ArrowUpRight, Bot, Check, ChevronRight, CircleAlert, FlaskConical, Inbox, Info, Repeat, Settings2, Undo2 } from "lucide-react";
import { Alert } from "@teamofsilicons/silicon-ui/alert";
import { AnimatedCounter } from "@teamofsilicons/silicon-ui/animated-counter";
import { Avatar } from "@teamofsilicons/silicon-ui/avatar";
import { Badge, type BadgeTone } from "@teamofsilicons/silicon-ui/badge";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { Dialog, DialogContent } from "@teamofsilicons/silicon-ui/dialog";
import { EmptyState } from "@teamofsilicons/silicon-ui/empty-state";
import { MoneyInput } from "@teamofsilicons/silicon-ui/money-input";
import { PageBar } from "@teamofsilicons/silicon-ui/page-bar";
import { Popover, PopoverContent, PopoverTrigger } from "@teamofsilicons/silicon-ui/popover";
import { Skeleton } from "@teamofsilicons/silicon-ui/skeleton";
import { SortableDataTable, type DataColumn } from "@teamofsilicons/silicon-ui/sortable-data-table";
import { useToastStack } from "@teamofsilicons/silicon-ui/toast-stack";
import { ApiError, api, day, usd, useLoad, words } from "./api";
import { siliconAvatarBox, siliconAvatarCells, siliconChoiceFromSeed } from "./creature";

/** The mark alone, in ink: the bar of public/logo.svg, drawn like the marks of the other Team of Silicons sites. */
export const Mark = () => <svg className="brandMark" viewBox="0 0 24 11" fill="currentColor" aria-hidden="true"><rect width="24" height="11" rx="2" /></svg>;
/** The mark and the name, as every Team of Silicons site writes them. */
export const Brand = () => (
  <a href="/" className="brand" aria-label="Team of Silicons Payments" translate="no">
    <Mark />
    <span className="brandText">Team of Silicons <b>Payments</b></span>
  </a>
);

/** Always there with pretend money, so nobody takes it for real money. Live says so too, for as long as Razorpay runs on test keys. */
export function MoneyBar({ test }: { test: boolean }) {
  const early = useLoad<any>(test ? null : "/v1/meta").data?.razorpay_key_id?.startsWith("rzp_test_");
  if (!test && !early) return null;
  return <div className="testBar" role="status"><FlaskConical size={14} aria-hidden="true" /> {test ? "Test mode. Pretend money: nothing reaches a bank." : "Not open for real money yet: no card is charged."}</div>;
}

/** Whose card it is: a picture, a name and an id, with room for a word about it at the end. */
export const CardHead = ({ face, name, id, children }: { face: ReactNode; name: ReactNode; id?: ReactNode; children?: ReactNode }) => (
  <span className="cardHead">{face}<span className="whoText"><span className="cardName">{name}</span>{id ? <span className="cardId">{id}</span> : null}</span>{children}</span>
);

/** The browser tab's title, for as long as the page is open. */
export const useTitle = (title: string) => useEffect(() => {
  document.title = `${title} · Silicon Payments`;
  return () => { document.title = "Silicon Payments"; };
}, [title]);

export function Page({ title, parent, actions, children, wide }: { title: string; parent?: { label: string; href: string }; actions?: ReactNode; children: ReactNode; wide?: boolean }) {
  useTitle(title);
  return (
    <>
      <PageBar title={title} parent={parent} actions={actions} />
      <div className={wide ? "page wide" : "page"}>{children}</div>
    </>
  );
}

/** Where a heading's words lead when there is more than it shows. */
export const SeeAll = ({ href, children = "See All" }: { href: string; children?: string }) => <a className="seeAll" href={href}>{children}<ChevronRight size={16} aria-hidden="true" /></a>;

export function Section({ title, description, actions, see, children }: { title: string; description?: ReactNode; actions?: ReactNode; see?: string; children: ReactNode }) {
  return (
    <section className="section">
      <header className="sectionHead">
        <div className="sectionTitle">
          <h2>{title}</h2>
          {description ? (
            <Popover>
              <PopoverTrigger className="about" aria-label={`About ${title}`}><Info size={14} aria-hidden="true" /></PopoverTrigger>
              <PopoverContent align="start" className="aboutText">{description}</PopoverContent>
            </Popover>
          ) : null}
        </div>
        {actions ? <div className="row tight">{actions}</div> : null}
        {see ? <SeeAll href={see} /> : null}
      </header>
      {children}
    </section>
  );
}

/** A list of things: a mark, a title over one quiet line, and an amount or an action at the end. With `href` the whole row is the link. */
export const Rows = ({ children, label }: { children: ReactNode; label?: string }) => <ul className="rows" aria-label={label}>{children}</ul>;
export function Row({ icon, tone = "", lead, title, detail, amount, end, href, wideEnd }: { icon?: ReactNode; tone?: "" | "in" | "warning" | "danger"; lead?: ReactNode; title: ReactNode; detail?: ReactNode; amount?: ReactNode; end?: ReactNode; href?: string; wideEnd?: boolean }) {
  const words = (
    <>
      {lead ?? (icon ? <span className={`rowIcon ${tone}`} aria-hidden="true">{icon}</span> : null)}
      <span className="rowBody">
        <span className="rowTitle">{title}</span>
        {detail ? <span className="rowDetail">{detail}</span> : null}
      </span>
      {amount !== undefined ? <span className="rowAmount">{amount}</span> : null}
    </>
  );
  if (href) return <li className="linked"><a className="rowLink" href={href}>{words}<ChevronRight className="chevron" size={16} aria-hidden="true" /></a>{end ? <span className="rowEnd" style={{ paddingInlineEnd: "var(--space-group)" }}>{end}</span> : null}</li>;
  return <li className={wideEnd ? "wideEnd" : undefined}>{words}{end ? <span className="rowEnd">{end}</span> : null}</li>;
}

/** How much of something is left, as one flat bar in its owner's colour. */
export function Bar({ value, max, colour, label }: { value: number; max: number; colour?: string; label: string }) {
  const share = max > 0 ? Math.max(0, Math.min(1, value / max)) : 0;
  return <span className="bar" role="img" aria-label={label} style={{ "--tint": colour } as CSSProperties}>{share ? <span style={{ width: `${share * 100}%` }} /> : null}</span>;
}

export const Box = ({ children, className = "" }: { children: ReactNode; className?: string }) => <div className={`box ${className}`}>{children}</div>;

/** How a number moved against the period before it. */
export function change(now: number, before: number): string | undefined {
  if (!before) return now ? "new" : undefined;
  const moved = ((now - before) / Math.abs(before)) * 100;
  return `${moved >= 0 ? "+" : ""}${moved.toFixed(Math.abs(moved) < 10 ? 1 : 0)}%`;
}

export function Stat({ label, value, hint, moved, tone }: { label: string; value: ReactNode; hint?: ReactNode; moved?: string; tone?: "good" | "bad" }) {
  const down = moved?.startsWith("-");
  return (
    <div className="stat">
      <span className="statLabel">{label}</span>
      <span className="statValue">{value}</span>
      <span className="statHint">
        {moved ? <span className={(tone ? tone === "bad" : down) ? "down" : "up"}>{moved}</span> : null}
        {hint}
      </span>
    </div>
  );
}
export const Stats = ({ children }: { children: ReactNode }) => <div className="stats">{children}</div>;

export function Problem({ error, retry }: { error?: Error | null; retry?: () => void }) {
  if (!error) return null;
  const hint = error instanceof ApiError ? error.hint : undefined;
  return (
    <Alert tone="danger" title={error.message}>
      {hint}
      {retry ? <Button className="retry" size="sm" variant="secondary" onClick={retry}>Try Again</Button> : null}
    </Alert>
  );
}

/** Draws what a load gave, or that it is loading, or why it failed. */
export function Loaded<T>({ load, children, lines = 4 }: { load: { data?: T; error?: ApiError; loading: boolean; reload?: () => void }; children: (data: T) => ReactNode; lines?: number }) {
  if (load.data !== undefined) return <>{children(load.data)}</>;
  if (load.error) return <Problem error={load.error} retry={load.reload} />;
  return <Skeleton lines={lines} label="Loading" />;
}

export type Column<T> = { key: string; label: string; render?: (row: T) => ReactNode; numeric?: boolean; sortable?: boolean; width?: number | string };

export function Table<T extends Record<string, any>>({ rows, columns, empty, caption, rowKey = "id" }: { rows: T[]; columns: Column<T>[]; empty: { title: string; description: string; action?: ReactNode }; caption: string; rowKey?: string | ((row: T) => string) }) {
  if (!rows.length) return <EmptyState title={empty.title} description={empty.description} action={empty.action} />;
  const mapped: DataColumn<T>[] = columns.map(c => ({ key: c.key, label: c.label, numeric: c.numeric, width: c.width, sortable: c.sortable ?? false, render: c.render ? (_: unknown, row: T) => c.render!(row) : undefined }));
  return (
    <div className="table">
      <SortableDataTable rows={rows} columns={mapped} rowKey={rowKey as any} caption={caption} />
    </div>
  );
}

const TONES: Record<string, BadgeTone> = {
  paid: "success", active: "success", approved: "success", delivered: "success", available: "success", succeeded: "success", live: "success", subscribed: "success", sent: "success", matched: "success", ok: "success",
  open: "info", created: "info", requested: "info", pending: "info", shared: "info", test: "violet", monthly: "blue", once: "neutral", set_aside: "amber",
  past_due: "warning", paused: "warning", cancelling: "warning", retrying: "warning", partly_refunded: "warning", held: "warning", mismatch: "danger",
  failed: "danger", declined: "danger", frozen: "danger", reversed: "danger",
  cancelled: "neutral", expired: "neutral", closed: "neutral", refunded: "neutral", removed: "neutral", none: "neutral",
};
export const Status = ({ value, label }: { value: string | null | undefined; label?: string }) => (
  <Badge tone={TONES[value ?? ""] ?? "neutral"} size="sm">
    {label ?? words(value)}
  </Badge>
);

// Names and pictures for the ids a page shows, asked for together and kept while the site is open.
type Person = { id: string; uuid?: string; display_name?: string; pfp_url?: string };
const people = new Map<string, Person | null>();
const watching = new Set<() => void>();
let asking: string[] = [];
function person(id: string): Person | null | undefined {
  if (!people.has(id) && /^(c|si):/.test(id) && !asking.includes(id)) {
    if (!asking.length) setTimeout(() => {
      const ids = asking;
      asking = [];
      api<{ items: Person[] }>(`/v1/people?ids=${ids.map(encodeURIComponent).join(",")}`).then(({ items }) => {
        for (const id of ids) people.set(id, items.find(item => item.id === id) ?? null);
        watching.forEach(changed => changed());
      }, () => undefined);
    });
    asking.push(id);
  }
  return people.get(id);
}
const watch = (changed: () => void) => (watching.add(changed), () => void watching.delete(changed));

/** Silicon Accounts gives everyone a picture; for a Silicon that never chose one, the same picture is drawn here from its uuid. */
const drawn = (src?: string | null) => !src || /\/pfp\/(carbon|silicon)(\?|$)/.test(src);
function SiliconPicture({ uuid, src }: { uuid: string; src?: string | null }) {
  const choice = useMemo(() => siliconChoiceFromSeed(uuid), [uuid]);
  if (!drawn(src)) return <img src={src!} alt="" />;
  const box = siliconAvatarBox(choice);
  return (
    <svg viewBox={`${box.x} ${box.y} ${box.size} ${box.size}`} shapeRendering="crispEdges" aria-hidden="true">
      {siliconAvatarCells(choice).map(cell => <rect key={`${cell.r},${cell.c}`} x={cell.c} y={cell.r} width={1.05} height={1.05} fill={cell.color} />)}
    </svg>
  );
}

/** A Carbon's or a Silicon's profile picture, 28px, or 40px when it is large. */
export function Face({ id, uuid, name, src, large }: { id?: string | null; uuid?: string | null; name?: string | null; src?: string | null; large?: boolean }) {
  const known = id ?? "unknown";
  const silicon = known.startsWith("si:");
  const found = useSyncExternalStore(watch, () => (silicon ? uuid : src) ? undefined : person(known));
  const seed = uuid ?? found?.uuid;
  if (silicon && seed) return <span className={large ? "face lg" : "face"}><SiliconPicture uuid={seed} src={src ?? found?.pfp_url} /></span>;
  return <Avatar name={name ?? found?.display_name ?? known.replace(/^[a-z]+:/, "")} src={src ?? found?.pfp_url ?? undefined} size={large ? "lg" : "sm"} />;
}

/** A Carbon or Silicon: its picture, its name when it has one, and its c:id or si:id. */
export const Who = ({ id, name, src, uuid }: { id?: string | null; name?: string | null; src?: string | null; uuid?: string | null }) => {
  const known = id ?? "unknown";
  const found = useSyncExternalStore(watch, () => (name ? undefined : person(known)));
  const named = [name, found?.display_name].find(n => n && n !== id) ?? null;
  return (
    <span className="who">
      <Face id={id} name={named} src={src} uuid={uuid} />
      <span className="whoText">
        <span className="whoName">{named ?? known}</span>
        {named ? <span className="whoId">{known}</span> : null}
      </span>
    </span>
  );
};

const REDUCE = matchMedia("(prefers-reduced-motion: reduce)");
/** Whether this person asked for less motion. */
const useStill = () => useSyncExternalStore(changed => (REDUCE.addEventListener("change", changed), () => REDUCE.removeEventListener("change", changed)), () => REDUCE.matches);

/**
 * The same short animation in every checkout: the money goes into the Silicon Balance, then on to the app. It is how
 * people learn that one Silicon Balance pays for all of their apps. Without an app the money stays in the balance.
 */
export function MoneyFlow({ you, added = 0, price = 0, before, app, purse = "Silicon Balance", onDone }: { you: { face: ReactNode; name: string; note?: string }; added?: number; price?: number; before: number | null; app?: { name: string; icon: ReactNode }; purse?: string; onDone?: () => void }) {
  const still = useStill();
  const end = app ? 2 : 1;
  const [step, setStep] = useState(still ? end : added ? 0 : 1);
  useEffect(() => {
    if (step >= end) return onDone?.();
    const next = setTimeout(() => setStep(step + 1), 950);
    return () => clearTimeout(next);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- onDone only says that the last step was reached
  }, [step]);
  const shown = before === null ? null : before + (step > 0 ? added : 0) - (step > 1 ? price : 0);
  const track = (at: number, amount: number) => <div className={`flowTrack ${!amount ? "" : step === at ? "moving" : step > at ? "done" : ""}`}>{amount ? <span>{usd(amount)}</span> : null}</div>;
  return (
    <div className={app ? "flow" : "flow two"} role="img" aria-label={[added ? `${usd(added)} went into the ${purse}.` : "", app ? `${usd(price)} went from the ${purse} to ${app.name}.` : ""].join(" ").trim()}>
      <div className="flowStop landed">
        <span className="flowIcon">{you.face}</span>
        <span className="flowName">{you.name}</span>
        <span className="flowNote">{you.note}</span>
      </div>
      {track(0, added)}
      <div className={step > 0 ? "flowStop landed" : "flowStop"}>
        <span className="flowIcon purse"><Mark /></span>
        <span className="flowName">{purse}</span>
        <span className="flowNote">{shown === null ? "" : <AnimatedCounter value={shown / 100} prefix="$" decimals={2} />}</span>
      </div>
      {app ? (
        <>
          {track(1, price)}
          <div className={step > 1 ? "flowStop landed" : "flowStop"}>
            <span className="flowIcon">{app.icon}{step > 1 ? <Check className="flowCheck" size={12} strokeWidth={3} /> : null}</span>
            <span className="flowName">{app.name}</span>
          </div>
        </>
      ) : null}
    </div>
  );
}

/** The number a page is about, what can be done with it at its end, and the smaller numbers under it. `purse` is for the Silicon Balance itself. */
export function Hero({ purse, label, cents: amount, note, actions, facts = [] }: { purse?: boolean; label: string; cents: number; note?: ReactNode; actions?: ReactNode; facts?: ([string, ReactNode] | null)[] }) {
  const shown = facts.filter(fact => !!fact);
  return (
    <section className={purse ? "hero purse" : "hero"}>
      {purse ? <Mark /> : null}
      <div className="heroText">
        <span className="heroLabel">{label}</span>
        <span className="heroValue"><AnimatedCounter value={Math.abs(amount) / 100} prefix={amount < 0 ? "−$" : "$"} decimals={2} /></span>
        {note ? <span className="muted">{note}</span> : null}
      </div>
      {actions ? <div className="row">{actions}</div> : null}
      {shown.length ? <dl className="heroFacts">{shown.map(fact => <div key={fact[0]}><dt>{fact[0]}</dt><dd>{fact[1]}</dd></div>)}</dl> : null}
    </section>
  );
}

const ICONS: [RegExp, typeof Bot, string][] = [
  [/past_due|failed/, CircleAlert, ""],
  [/^topup|refund_reversed/, ArrowDownLeft, "in"],
  [/refund/, Undo2, ""],
  [/^(payment|renewal|subscription|app_fund)/, ArrowUpRight, ""],
  [/^request/, Inbox, ""],
  [/^budget/, Bot, ""],
  [/^auto_topup/, Repeat, ""],
];
const CLOCK = new Intl.DateTimeFormat("en", { hour: "numeric", minute: "2-digit" });

/** The amount has a column of its own, and people know themselves as "You". */
const told = (e: any, me?: string) => {
  const text: string = (e.cents ? e.summary.replace(`, ${usd(Math.abs(e.cents))} (`, " (") : e.summary).replace(` refunded to ${me} `, " refunded to you ");
  if (!me || !text.startsWith(me) || /[\w.-]/.test(text.charAt(me.length))) return text;
  const [said, ...note] = text.split(': "');
  // An answer to your own request is about you; the reason someone wrote stays as they wrote it.
  if (/^['’]s request:/.test(text.slice(me.length))) return [`Your${said.slice(me.length + 2)}`.replace("for them", "for you").replace("gave them", "gave you").replace("from their budget", "from your budget"), ...note].join(': "');
  return `You${text.slice(me.length)}`.replace(/^You['’]s/, "Your").replace("You is ", "You are ").replace("You was ", "You were ").replace("You now has ", "You now have ").replace(" of its budget", " of your budget");
};

/** What happened to the money, newest first and a day at a time, the way a bank statement reads. `me` is the id to call "You". */
export function Activity({ items, empty, nested, me }: { items: any[]; empty: { title: string; description: string }; nested?: boolean; me?: string }) {
  if (!items.length) return <EmptyState title={empty.title} description={empty.description} />;
  const Day = nested ? "h3" : "h2";
  const days = new Map<string, any[]>();
  const named = (at: number) => ({ [day(Date.now() / 1000)]: "Today", [day(Date.now() / 1000 - 86400)]: "Yesterday" })[day(at)] ?? day(at);
  for (const e of items) days.set(named(e.at), [...(days.get(named(e.at)) ?? []), e]);
  return (
    <div className="feed">
      {[...days].map(([date, entries]) => (
        <section key={date}>
          <Day className="feedDay">{date}</Day>
          <Rows>
            {entries.map(e => {
              const [, Icon, tone] = ICONS.find(([kinds]) => kinds.test(e.kind)) ?? [null, Settings2, ""];
              return (
                <Row key={e.id} icon={<Icon size={16} />} tone={/past_due|failed/.test(e.kind) ? "danger" : tone as "in" | ""} title={told(e, me)}
                  href={e.ref && e.kind === "topup" ? `/add-money/${e.ref}` : e.ref && e.kind === "payment" ? `/payments/${e.ref}` : undefined}
                  detail={`${CLOCK.format(e.at * 1000)}${e.actor_label === me || e.summary.startsWith(e.actor_label) ? "" : ` · ${e.actor_label === "system" ? "automatic" : e.actor_label}`}${e.admin ? " · Team of Silicons admin" : ""}${e.reason ? ` · Reason: ${e.reason}` : ""}`}
                  amount={e.cents ? <span className={e.cents > 0 ? "up" : undefined}>{e.cents > 0 ? "+" : "−"}{usd(Math.abs(e.cents))}</span> : undefined} />
              );
            })}
          </Rows>
        </section>
      ))}
    </div>
  );
}

/** Runs a change: one at a time, with what went wrong kept for the page and a toast when it worked. */
export function useAct() {
  const { toast } = useToastStack();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<Error | null>(null);
  const act = useCallback(
    async (change: () => Promise<unknown>, done?: string) => {
      setBusy(true);
      setError(null);
      try {
        await change();
        if (done) toast({ type: "success", title: done });
        return true;
      } catch (e) {
        setError(e instanceof Error ? e : new Error(String(e)));
        return false;
      } finally {
        setBusy(false);
      }
    },
    [toast],
  );
  return { act, busy, error, clear: () => setError(null) };
}

/** A dialog that asks for what a change needs, makes it, and closes when it worked. */
/** Enter in a box that looks for something chooses it: it must not send the form with what was chosen before. */
export const enterChooses = (event: KeyboardEvent) => {
  if (event.key === "Enter" && (event.target as HTMLElement).getAttribute("role") === "combobox") event.preventDefault();
};

export function Ask({ open, onClose, title, description, action, keep = "Cancel", danger, disabled, done, onSubmit, children }: { open: boolean; onClose: () => void; title: string; description?: ReactNode; action: string; keep?: string; danger?: boolean; disabled?: boolean; done?: string; onSubmit: () => Promise<unknown>; children?: ReactNode }) {
  const { act, busy, error, clear } = useAct();
  const close = () => {
    clear();
    onClose();
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (await act(onSubmit, done)) close();
  };
  return (
    <Dialog open={open} onOpenChange={next => !next && close()}>
      <DialogContent title={title} description={description}>
        <form className="form" onSubmit={submit} onKeyDown={enterChooses}>
          {children}
          <Problem error={error} />
          <div className="formEnd">
            <Button type="button" variant="ghost" onClick={close}>
              {keep}
            </Button>
            <Button type="submit" variant={danger ? "danger" : "primary"} loading={busy} disabled={disabled}>
              {action}
            </Button>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/**
 * An amount of dollars. `value` is dollars; read it with `cents()`. It is `null` when the field is empty, and also while its text can
 * be read in two ways ("10,50"). Then the browser refuses to send the form it is in; a button outside a form has to ask `field` first.
 */
export function Dollars({ label, value, onChange, description, quick, error, field }: { label: string; value: number | null; onChange: (value: number | null) => void; description?: string; quick?: number[]; error?: string; field?: Ref<HTMLInputElement> }) {
  // The field works in cents; the pages around it think in dollars.
  return <MoneyInput ref={field} label={label} value={value == null ? null : Math.round(value * 100)} onValueChange={v => onChange(v == null ? null : v / 100)} currency="USD" currencies={["USD"]} quickAdd={quick} description={description} error={error} />;
}

/** Lines of money that add up, the last one usually the total. */
export function Breakdown({ lines }: { lines: { label: string; cents: number; total?: boolean; hidden?: boolean; note?: string }[] }) {
  return (
    <dl className="breakdown">
      {lines
        .filter(line => !line.hidden || line.cents !== 0)
        .map(line => (
          <div key={line.label} className={line.total ? "total" : undefined}>
            <dt>
              {line.label}
              {line.note ? <span className="muted"> {line.note}</span> : null}
            </dt>
            <dd>{usd(line.cents)}</dd>
          </div>
        ))}
    </dl>
  );
}

/** Facts in two columns: what it is, and its value. */
export function Facts({ items }: { items: [string, ReactNode][] }) {
  return (
    <dl className="facts">
      {items
        .filter(([, value]) => value !== null && value !== undefined && value !== "")
        .map(([label, value]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>{value}</dd>
          </div>
        ))}
    </dl>
  );
}

/** Beside every button that takes real money. The pages open apart, so what was typed stays. */
export const Agree = () => <p className="agree">By paying you agree to the <a href="/terms" target="_blank">terms</a> and <a href="/refunds" target="_blank">refund policy</a>.</p>;
