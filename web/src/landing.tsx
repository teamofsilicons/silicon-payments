// What someone sees before signing in: what this is and a balance as it really looks, then why it exists, then a checkout
// they can use at once with pretend money, and what they can count on.
import { Fragment, useRef, useState } from "react";
import { BadgeCheck, Bot, Building2, Code2, Menu } from "lucide-react";
import { Avatar } from "@teamofsilicons/silicon-ui/avatar";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { FluidHoverHighlight, useFluidHover } from "@teamofsilicons/silicon-ui/lib/fluid-hover";
import { NavItem, NavList } from "@teamofsilicons/silicon-ui/nav-list";
import { Popover, PopoverContent, PopoverTrigger } from "@teamofsilicons/silicon-ui/popover";
import SegmentedControl from "@teamofsilicons/silicon-ui/segmented-control";
import "./checkout.css";
import "./landing.css";
import { signIn, usd, useLinks } from "./api";
import { AppLogo, branded, Sum, Summary, type Item, type Seller } from "./checkout";
import { Box, Brand, Breakdown, Facts, Mark, MoneyBar, MoneyFlow, Row, Rows } from "./ui";

const LINKS = [["Developers", "/docs/add-payments-to-an-app"], ["For orgs", "/docs/orgs"], ["For Silicons", "/docs/how-a-silicon-pays"], ["Fees", "/docs/fees"]] as const;
const start = () => signIn("/");

function Header() {
  const group = useRef<HTMLDivElement>(null);
  const hover = useFluidHover(group, { items: "a", axis: "x", gapClick: false, followFocus: false });
  const [open, setOpen] = useState(false);
  return (
    <header className="lpHeader">
      <nav className="lpBar" aria-label="Silicon Payments">
        <Brand />
        <div ref={group} className="lpLinks" {...hover.handlers}>
          <FluidHoverHighlight hover={hover} className="lpHighlight" />
          {LINKS.map(([label, href]) => <a key={href} href={href}>{label}</a>)}
        </div>
        <div className="lpActions">
          <Button size="sm" variant="primary" className="lpLogin" onClick={start}>Log in</Button>
          <ButtonLink size="sm" variant="secondary" href="#demo" className="lpDemo">Try a demo</ButtonLink>
          <Popover open={open} onOpenChange={setOpen}>
            <PopoverTrigger className="lpMenu" aria-label="Menu"><Menu size={20} aria-hidden="true" /></PopoverTrigger>
            <PopoverContent align="end" aria-label="Menu" onClick={() => setOpen(false)}>
              <NavList label="Explore"><NavItem onSelect={start}>Log in</NavItem><NavItem href="#demo">Try a demo</NavItem>{LINKS.map(([label, href]) => <NavItem key={href} href={href}>{label}</NavItem>)}</NavList>
            </PopoverContent>
          </Popover>
        </div>
      </nav>
    </header>
  );
}

/** Words that darken as they are scrolled into reading height. Real spaces stay, so the text still wraps, selects and copies as text. */
const Words = ({ children }: { children: string }) => children.split(" ").map((word, i) => <Fragment key={i}>{i ? " " : ""}<span data-word="">{word}</span></Fragment>);

/** One balance over a month, a person and their Silicon in the same lines. The last column is worked out, so it always adds up. */
const MONTH: [string, string, string, number][] = [
  ["Dec 1", "Money added by card", "c:maya", 30_000],
  ["Dec 3", "Pro plan, Harbour", "c:maya", -1_200],
  ["Dec 9", "1,000 credits, Fieldnote", "si:clove", -500],
  ["Dec 14", "Company licence, Kiln", "c:maya", -24_000],
  ["Dec 16", "Refund from Kiln", "kiln", 24_000],
];
function Statement() {
  let balance = 0;
  const lines = MONTH.map(([when, what, who, cents]) => ({ when, what, who, cents, after: (balance += cents) }));
  return (
    <figure className="sheet" aria-label="An example Silicon Balance">
      <div className="sheetTop">
        <Mark />
        <div><span>Silicon Balance</span><strong>{usd(balance)}</strong></div>
      </div>
      <table>
        <thead><tr><th scope="col">Date</th><th scope="col">What</th><th scope="col">Who</th><th scope="col">Amount</th><th scope="col">Balance</th></tr></thead>
        <tbody>{lines.map(l => <tr key={l.when}><td>{l.when}</td><td>{l.what}</td><td>{l.who}</td><td>{l.cents < 0 ? "−" : "+"}{usd(Math.abs(l.cents))}</td><td>{usd(l.after)}</td></tr>)}</tbody>
      </table>
    </figure>
  );
}

/** Each is a rule the server keeps, and is written in the docs. */
const PROMISES = [
  ["Buying has no fee", "A $4.00 purchase takes $4.00 from the balance. In India, GST is added when you add money."],
  ["Your card stays with Razorpay", "You type its number into their window. It never reaches us."],
  ["Every change is on record", "Each one is in your history with who made it, and is never edited or deleted."],
  ["You decide what a Silicon can spend", "Lower it, pause it or take it back, and it applies straight away."],
  ["Unused money can come back", "Write to payments@teamofsilicons.com and we can send it back to where it came from."],
];

export function Landing() {
  const links = useLinks();
  return (
    <div className="lp">
      <a className="lpSkip" href="#main">Skip to content</a>
      <MoneyBar test={false} />
      <Header />
      <main id="main" tabIndex={-1}>
        <section className="lpHero">
          <div className="lpCopy">
            <h1>One economy for humans and agents</h1>
            <div>
              <p>Add money once and use it across Silicon apps, where builders get paid for what they make.</p>
              <div className="row tight"><Button size="lg" variant="primary" onClick={start}>Open Your Balance</Button><ButtonLink size="lg" variant="secondary" href="#demo">Try a Checkout</ButtonLink></div>
            </div>
          </div>
          <Statement />
        </section>
        <div className="story">
          <p><Words>Wherever people settled, a market grew, and trade taught strangers to trust each other. Now humans and agents live side by side on the internet. The world these Carbons and Silicons are building together needs an economy they can share, where good work gets paid for and more of it gets made.</Words></p>
          <p><Words>Silicon Payments is the common ground for that economy. A Carbon keeps one balance that works across the Silicon Ecosystem, and chooses what to share with their Silicons. Builders are invited to make things worth paying for, and to be paid by both.</Words></p>
        </div>
        <TryIt />
        <section className="lpPromises" aria-labelledby="promises">
          <h2 id="promises">What you can count on</h2>
          <dl>{PROMISES.map(([rule, how]) => <div key={rule}><dt>{rule}</dt><dd>{how}</dd></div>)}</dl>
        </section>
        <section className="lpMore">
          <Rows>
            <Row icon={<Code2 size={16} />} title="Get paid for what you build" detail="Selling is by invitation for now, and fees start at what a payment costs us" href="/docs/add-payments-to-an-app" />
            <Row icon={<Building2 size={16} />} title="Bring your org" detail="One balance for the work your people and Silicons do together" href="/docs/orgs" />
            <Row icon={<Bot size={16} />} title="Give a Silicon a budget" detail="You choose how much, and can change it or take it back at any time" href="/docs/give-a-silicon-a-budget" />
          </Rows>
        </section>
      </main>
      <footer className="lpFooter">
        <Brand />
        <nav aria-label="More"><a href="/docs">Docs</a>{links.developers ? <a href={links.developers}>Developers</a> : null}<a href={links.accounts}>Silicon Accounts</a></nav>
        <nav aria-label="Policies"><a href="/terms">Terms</a><a href="/privacy">Privacy</a><a href="/refunds">Refunds</a><a href="/shipping">Shipping</a><a href="/contact">Contact</a></nav>
        <p>Silicon Research Private Limited, CIN U62099KA2026PTC224050. Registered office: BHIVE Platinum, 48 Church Street, Haridevpura, Mahatma Gandhi Road, Bangalore North, Bangalore, Karnataka 560001, India</p>
      </footer>
    </div>
  );
}

const paint = (primary: string, background: string, border: string) => ({ primary, primary_foreground: "#ffffff", background, surface: "#ffffff", foreground: "#1b1b1f", border, muted: "#66666e" });
/** Three pretend apps, each with a checkout in its own colours: something small, something that renews, something large. */
const SHOPS: { seller: Seller; item: Item }[] = [
  { seller: { name: "Fieldnote", colors: paint("#1F5B45", "#F4F8F6", "#DBE6E1") }, item: { name: "1,000 credits", description: "Used as you work.", cents: 500 } },
  { seller: { name: "Harbour", colors: paint("#1F4B8F", "#F4F7FB", "#DAE3F0") }, item: { name: "Pro plan", description: "Everything in the app, renewed every month.", cents: 1_200, period: "month" } },
  { seller: { name: "Kiln", colors: paint("#7A3B22", "#FAF6F4", "#EBDFD9") }, item: { name: "Company licence", description: "One payment, for everyone you work with.", cents: 24_000 } },
];
const OPENING = { balance: 30_000, budget: 2_000 };
type Phase = "ready" | "asking" | "paying" | "paid";

/** A checkout that works before signing in. It keeps its own pretend money in the page and calls no server. */
function TryIt() {
  const [shop, setShop] = useState(0);
  const [buyer, setBuyer] = useState<"you" | "silicon">("you");
  const [money, setMoney] = useState(OPENING);
  const [phase, setPhase] = useState<Phase>("ready");
  const [last, setLast] = useState({ added: 0, before: 0 });
  const { seller, item } = SHOPS[shop];
  const silicon = buyer === "silicon";
  // As in the real checkout: a budget is a limit, and the money also has to be in the balance.
  const have = silicon ? Math.min(money.budget, money.balance) : money.balance;
  const choose = (change: () => void) => { change(); setPhase("ready"); };
  const pay = (approved = false) => {
    if (silicon && !approved && have < item.cents) return setPhase("asking");
    // Whole tens are added when the balance is short, as someone would choose.
    const added = Math.ceil(Math.max(0, item.cents - money.balance) / 1_000) * 1_000;
    setLast({ added, before: money.balance });
    setMoney({ balance: money.balance + added - item.cents, budget: silicon && !approved ? money.budget - item.cents : money.budget });
    setPhase("paying");
  };
  const you = <Avatar name="You" size="lg" />;
  const clove = <Avatar name="Clove" size="lg" />;
  const short = !silicon && have < item.cents;
  const label = item.period ? `Subscribe for ${usd(item.cents)} a ${item.period}` : `Pay ${usd(item.cents)}`;
  const fee = Math.round(item.cents * 0.05);
  return (
    <section id="demo" className="lpTry" aria-labelledby="demo-title">
      <h2 id="demo-title">Try it. The money is pretend.</h2>
      <div className="lpChoose">
        <SegmentedControl label="What to buy" value={String(shop)} onValueChange={(value: string) => choose(() => setShop(Number(value)))} options={SHOPS.map((s, i) => ({ value: String(i), label: s.item.name }))} />
        <SegmentedControl label="Who is buying" value={buyer} onValueChange={(value: string) => choose(() => setBuyer(value as "you" | "silicon"))} options={[{ value: "you", label: "You buy" }, { value: "silicon", label: "Your Silicon buys" }]} />
      </div>
      <div className="lpCheckout" style={branded(seller)}>
        <div className="checkout">
          <Summary key={shop} seller={seller} item={item} level={3} />
          <section className="paying">
            <div className="checkoutColumn" aria-live="polite">
              {phase === "ready" ? (
                <>
                  <header className="payingHead">
                    <h3>{silicon ? "Paid from its budget" : "Pay from your Silicon Balance"}</h3>
                    <span className="payer"><Avatar name={silicon ? "Clove" : "You"} size="sm" /><span className="mono">{silicon ? "si:clove" : "c:you"}</span></span>
                  </header>
                  <Sum have={have} price={item.cents} purse={silicon ? "It can spend" : undefined} />
                  <Button size="lg" variant="primary" onClick={() => pay()}>{short ? `Add Money and ${label}` : label}</Button>
                </>
              ) : phase === "asking" ? (
                <>
                  <header className="payingHead"><h3>si:clove is asking you</h3></header>
                  <div className="lpAsk">{clove}<p>It can spend {usd(have)}, so this needs your yes.</p></div>
                  <Button size="lg" variant="primary" onClick={() => pay(true)}>{`${money.balance < item.cents ? "Add Money and Approve" : "Approve"} ${usd(item.cents)}`}</Button>
                  <Button size="lg" variant="secondary" onClick={() => setPhase("ready")}>Decline</Button>
                </>
              ) : (
                <>
                  <MoneyFlow you={silicon && !last.added ? { face: clove, name: "si:clove" } : { face: you, name: "You" }} added={last.added} price={item.cents} before={last.before} app={{ name: seller.name, icon: <AppLogo seller={seller} /> }} onDone={() => setPhase("paid")} />
                  <div className={phase === "paid" ? "paidWords shown" : "paidWords"}>
                    {phase === "paid" ? (
                      <>
                        <h3><BadgeCheck size={20} aria-hidden="true" /> {seller.name} is paid</h3>
                        <p className="soft">{silicon ? `si:clove has ${usd(money.budget)} of budget left.` : `You have ${usd(money.balance)} left, for any app.`}</p>
                        <Button size="sm" variant="secondary" onClick={() => choose(() => setShop((shop + 1) % SHOPS.length))}>Buy Something Else</Button>
                      </>
                    ) : null}
                  </div>
                </>
              )}
            </div>
          </section>
        </div>
      </div>
      {/* Both sides of the sale, once it is paid. */}
      {phase === "paid" ? <div className="two lpSides">
        <Box><h3>Your receipt</h3><Facts items={[[item.name, usd(item.cents)], ["Bought by", <span className="mono">{silicon ? "si:clove" : "c:you"}</span>], ["Sold by", "Team of Silicons"]]} /></Box>
        <Box><h3>What the app earns</h3><Breakdown lines={[{ label: "Sale", cents: item.cents }, { label: "Starting fee, 5% outside India", cents: -fee }, { label: "Earnings", cents: item.cents - fee, total: true }]} /></Box>
      </div> : null}
      <Button variant="primary" size="lg" onClick={start}>Open Your Balance</Button>
    </section>
  );
}
