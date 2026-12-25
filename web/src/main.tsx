// The site's frame: who is signed in, which page the address means, and the sidebar around it.
import { StrictMode, useEffect, useMemo, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { BookOpen, Bot, Building2, Code2, FlaskConical, History as HistoryIcon, House, Inbox, LayoutGrid, LogOut, Plus, Receipt, Repeat, Scale, ShieldCheck, Store, UserRoundPlus, UsersRound } from "lucide-react";
import { AccountMenu, AccountMenuAvatar, AccountMenuItem, AccountMenuSeparator } from "@teamofsilicons/silicon-ui/account-menu";
import { AppShell } from "@teamofsilicons/silicon-ui/app-shell";
import { Badge } from "@teamofsilicons/silicon-ui/badge";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import type { CommandItem } from "@teamofsilicons/silicon-ui/command-palette";
import { EmptyState } from "@teamofsilicons/silicon-ui/empty-state";
import { NavItem, NavList, NavSection } from "@teamofsilicons/silicon-ui/nav-list";
import SegmentedControl from "@teamofsilicons/silicon-ui/segmented-control";
import { Skeleton } from "@teamofsilicons/silicon-ui/skeleton";
import { ToastStack, ToastStackProvider, useToastStack } from "@teamofsilicons/silicon-ui/toast-stack";
import "allo-font/allo.css";
import "@teamofsilicons/silicon-ui/styles.css";
import "./styles.css";
import { CHANGED, api, navigate, setMode, signIn, useLoad, useMode, usePath, type Mode } from "./api";
import { AddMoney, Budgets, FinishTopUp, History, Org, PaymentPage, Payments, Requests, Subscriptions } from "./account";
import { Admin } from "./admin";
import { Checkout } from "./checkout";
import { Demo, DemoResult } from "./demo";
import { Docs, POLICIES } from "./docs";
import { Home } from "./home";
import { Landing } from "./landing";
import { Seller, SellerApps, rememberedApps } from "./seller";
import { Brand, Mark, MoneyBar, Page, Problem } from "./ui";

type Account = { id: string; uuid: string; display_name?: string; pfp_url?: string; org_name?: string | null };
export type Me = {
  account: Account;
  kind: "carbon" | "silicon";
  custodian: { id: string } | null;
  org: { org_id: string; name: string; admin: boolean } | null;
  admin: boolean;
};

const ACCOUNTS = "https://accounts.teamofsilicons.com";
const DEVELOPERS = "https://developers.teamofsilicons.com";
/** Silicon Accounts' account chooser: it lists the person's own and work accounts. */
const ADD_ACCOUNT = "/auth/start?prompt=select_account";

/** Whether the page shows pretend money: a demo always does, and what admins decide about is always real. */
const pretend = (path: string, mode: Mode) => /^\/(sell\/)?demo(\/|$)/.test(path) || (mode === "test" && !/^\/admin(\/payouts|\/sellers|\/reconciliations)?$/.test(path));

type Place = { href: string; label: string; icon: ReactNode; hint: string; group?: "Selling" | "Team of Silicons"; count?: number };

function Shell({ me, path, children }: { me: Me; path: string; children: ReactNode }) {
  const mode = useMode();
  const { toast } = useToastStack();
  const carbon = me.kind === "carbon";
  const requests = useLoad<{ items: unknown[] }>(carbon ? `/v1/requests?mode=${mode}&status=open` : null);
  // Answering one changes the count beside it.
  useEffect(() => {
    window.addEventListener(CHANGED, requests.reload);
    return () => window.removeEventListener(CHANGED, requests.reload);
  }, [requests.reload]);
  const others = useLoad<{ accounts: Account[] }>("/v1/auth/accounts").data?.accounts ?? [];
  const waiting = requests.data?.items.length ?? 0;
  const at = (href: string) => (href === "/" ? path === "/" || path.startsWith("/add-money") : path === href || path.startsWith(`${href}/`));

  // One list for the sidebar and the search palette, so they can never disagree.
  const places: Place[] = [
    { href: "/", label: "Home", icon: <House size={18} />, hint: carbon ? "Your balance, and what needs you" : "What you can spend" },
    ...(carbon && me.org?.admin !== false ? [{ href: "/budgets", label: "Budgets", icon: <Bot size={18} />, hint: me.org ? "What each member can spend" : "What each of your Silicons can spend" }] : []),
    { href: "/requests", label: "Requests", icon: <Inbox size={18} />, hint: carbon ? "Silicons asking for money" : "What you asked your custodian for", count: waiting },
    { href: "/subscriptions", label: "Subscriptions", icon: <Repeat size={18} />, hint: "What renews, and when" },
    { href: "/payments", label: "Payments", icon: <Receipt size={18} />, hint: "Everything bought, with receipts" },
    { href: "/history", label: "History", icon: <HistoryIcon size={18} />, hint: "Every change to the balance" },
    ...(me.org?.admin ? [{ href: "/org", label: me.org.name, icon: <Building2 size={18} />, hint: "Spending by member and by app" }] : []),
    ...(carbon ? [{ href: "/demo", label: "Try a Demo", icon: <FlaskConical size={18} />, hint: "Buy something with pretend money", group: "Selling" as const }] : []),
    ...(carbon ? [{ href: "/sell", label: "Your Apps", icon: <Store size={18} />, hint: "Sales, customers and payouts", group: "Selling" as const }] : []),
    ...(carbon ? rememberedApps().map(app => ({ href: `/sell/${app}`, label: localStorage.getItem(`silicon-payments:apps:${app}`) ?? app, icon: <LayoutGrid size={18} />, hint: "Sales, customers and payouts", group: "Selling" as const })) : []),
    ...(me.admin ? [
      { href: "/admin", label: "Admin", icon: <ShieldCheck size={18} />, hint: "Every balance, payout and seller", group: "Team of Silicons" as const },
      { href: "/admin/economics", label: "Unit Economics", icon: <Scale size={18} />, hint: "What each top-up costs", group: "Team of Silicons" as const },
    ] : []),
  ];
  // Admin's own tabs live under /admin, so the longest matching address is the current place.
  const current = places.filter(place => at(place.href)).sort((a, b) => b.href.length - a.href.length)[0]?.href;
  const rows = (group?: Place["group"]) =>
    places.filter(place => place.group === group).map(place => (
      <NavItem key={place.href} href={place.href} icon={place.icon} active={place.href === current} trailing={place.count ? <Badge tone="warning" size="sm" aria-label={`${place.count} waiting`}>{place.count}</Badge> : undefined}>
        {place.label}
      </NavItem>
    ));

  const signOut = async () => {
    await api("/v1/auth/logout", "POST").catch(() => undefined);
    location.assign("/");
  };
  const switchTo = (uuid: string) =>
    // A full page load, so nothing of the last account stays on the page.
    api("/v1/auth/switch", "POST", { account_uuid: uuid }).then(() => location.assign("/"), (error: Error) => toast({ type: "error", title: error.message }));
  const line = (account: Account) => (account.org_name ? `${account.id} · ${account.org_name}` : account.id);
  const signedIn = [{ ...me.account, org_name: me.org?.name }, ...others];

  const commands = useMemo<CommandItem[]>(() => [
    ...places.map(place => ({ id: place.href, label: place.label, description: place.hint, group: "Go to", icon: place.icon, keywords: ["go", "open"] })),
    ...(carbon ? [{ id: "/add-money", label: "Add Money", description: "Top up the Silicon Balance", group: "Go to", icon: <Plus size={16} />, keywords: ["top up", "topup", "pay", "card", "upi"] }] : []),
    { id: "mode", label: mode === "test" ? "Switch to Live Money" : "Switch to Test Mode", description: mode === "test" ? "Real money" : "Pretend money, for trying things", group: "Actions", icon: <FlaskConical size={16} />, keywords: ["test", "live", "sandbox", "mode"] },
    ...others.map(account => ({ id: `account:${account.uuid}`, label: `Switch to ${account.display_name || account.id}`, description: line(account), group: "Accounts", icon: <UsersRound size={16} />, keywords: ["account", "switch", "org"] })),
    { id: ADD_ACCOUNT, label: "Add Another Account", description: "A personal or a work account", group: "Accounts", icon: <UserRoundPlus size={16} />, keywords: ["sign in", "org", "work"] },
    { id: "sign-out", label: "Sign Out", description: "Sign this browser out of Silicon Payments", group: "Accounts", icon: <LogOut size={16} />, keywords: ["logout", "log out"] },
    { id: "/docs", label: "Docs", description: "How Silicon Payments works", group: "Other sites", icon: <BookOpen size={16} />, keywords: ["help", "guide", "api"] },
    { id: DEVELOPERS, label: "Developers", description: "Add payments to an app", group: "Other sites", icon: <Code2 size={16} />, keywords: ["build", "apps", "sell"] },
    // eslint-disable-next-line react-hooks/exhaustive-deps -- places and others are rebuilt every render from these
  ], [path, mode, waiting, others.length, me.account.uuid]);
  const run = ({ id }: CommandItem) => {
    if (id === "mode") setMode(mode === "test" ? "live" : "test");
    else if (id === "sign-out") void signOut();
    else if (id.startsWith("account:")) void switchTo(id.slice(8));
    else if (id.startsWith("/auth/") || id.startsWith("http")) location.assign(id);
    else navigate(id);
  };

  const account = (place: "sidebar" | "menu") => (
    <div className="sideFoot">
      <SegmentedControl className="modeSwitch" label="Money" size="xs" value={mode} onValueChange={value => setMode(value as Mode)} options={[{ value: "live", label: "Live" }, { value: "test", label: "Test" }]} />
      <AccountMenu name={me.account.display_name || me.account.id} avatarSrc={me.account.pfp_url} showIdentity={false} presentation={place === "menu" ? "list" : "menu"}>
        {signedIn.map(account => (
          <AccountMenuItem key={account.uuid} icon={<AccountMenuAvatar name={account.display_name || account.id} src={account.pfp_url} />} description={line(account)} current={account.uuid === me.account.uuid} onClick={() => (account.uuid === me.account.uuid ? undefined : switchTo(account.uuid))}>
            {account.display_name || account.id}
          </AccountMenuItem>
        ))}
        <AccountMenuSeparator />
        <AccountMenuItem href={ADD_ACCOUNT} icon={<UserRoundPlus size={16} />}>Add Another Account</AccountMenuItem>
        <AccountMenuItem href={`${ACCOUNTS}/linked-accounts`} target="_blank" rel="noreferrer" icon={<UsersRound size={16} />}>Your Accounts</AccountMenuItem>
        <AccountMenuItem onClick={signOut} icon={<LogOut size={16} />}>Sign Out</AccountMenuItem>
      </AccountMenu>
    </div>
  );
  return (
    <AppShell
      brand={<Brand />}
      brandMark={<a href="/" className="brand" aria-label="Team of Silicons Payments"><Mark /></a>}
      mainId="page"
      storageKey="silicon-payments:sidebar:2"
      steps={[200, 248, 296]}
      account={account}
      commands={commands}
      onCommand={run}
      commandsLabel="Search pages and actions"
      commandsPlaceholder="Search pages and actions"
      links={
        <>
          <ButtonLink href={DEVELOPERS} variant="soft" size="xs" target="_blank" rel="noreferrer">Developers</ButtonLink>
          <ButtonLink href="/docs" variant="soft" size="xs">Docs</ButtonLink>
        </>
      }
      nav={
        <NavList label="Silicon Payments" className="sideNav">
          {rows()}
          {carbon ? <NavSection label="Selling">{rows("Selling")}</NavSection> : null}
          {me.admin ? <NavSection label="Team of Silicons">{rows("Team of Silicons")}</NavSection> : null}
        </NavList>
      }
    >
      <MoneyBar test={pretend(path, mode)} />
      {children}
    </AppShell>
  );
}

function Routes({ me, path }: { me: Me; path: string }) {
  const [, first, second, third, fourth] = path.split("/").map(decodeURIComponent);
  switch (first) {
    case "":
      return <Home me={me} />;
    case "add-money":
      return second ? <FinishTopUp id={second} /> : <AddMoney />;
    case "budgets":
      return <Budgets me={me} />;
    case "requests":
      return <Requests me={me} />;
    case "subscriptions":
      return <Subscriptions me={me} />;
    case "payments":
      return second ? <PaymentPage id={second} /> : <Payments me={me} />;
    case "history":
      return <History me={me} />;
    case "org":
      return <Org me={me} />;
    case "demo":
      return second ? <DemoResult me={me} id={second} /> : <Demo me={me} />;
    case "sell":
      // Everyone's demo shop answers to /sell/demo; the server knows it by the account that owns it.
      return second ? <Seller key={second} app={second === "demo" ? `demo:${me.account.uuid}` : second} home={`/sell/${second}`} tab={third ?? "overview"} id={fourth} /> : <SellerApps />;
    case "admin":
      return <Admin tab={second ?? "overview"} />;
    default:
      return <Page title="Page Not Found"><EmptyState title="There is no page at this address" description="Check the address, or start again from Home." action={<ButtonLink href="/" variant="primary">Go to Home</ButtonLink>} /></Page>;
  }
}

function App() {
  const path = usePath();
  const me = useLoad<Me>("/v1/me");
  // Links inside the site change the page without loading the site again.
  useEffect(() => {
    const follow = (event: MouseEvent) => {
      if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      const link = (event.target as Element | null)?.closest?.("a[href]") as HTMLAnchorElement | null;
      if (!link || link.target || link.origin !== location.origin || link.hasAttribute("download")) return;
      if (link.pathname.startsWith("/auth/") || link.pathname.startsWith("/v1/")) return;
      // The browser itself goes to a part of the page that is open.
      if (link.hash && link.pathname + link.search === location.pathname + location.search) return;
      event.preventDefault();
      navigate(link.pathname + link.search + link.hash);
    };
    document.addEventListener("click", follow);
    return () => document.removeEventListener("click", follow);
  }, []);

  const signedOut = me.error?.status === 401;
  if (path.startsWith("/checkout/")) return <Checkout id={decodeURIComponent(path.split("/")[2] ?? "")} me={me.data ?? null} settled={!me.loading} />;
  if (path === "/docs" || path.startsWith("/docs/")) return <Docs page={path.split("/")[2] ?? "README"} signedIn={me.loading ? undefined : !!me.data} />;
  if (POLICIES.includes(path.slice(1))) return <Docs page={path.slice(1)} signedIn={me.loading ? undefined : !!me.data} />;
  if (signedOut && path === "/") return <Landing />;
  if (signedOut) {
    signIn();
    return null;
  }
  if (me.error) return <div className="page"><Problem error={me.error} retry={me.reload} /></div>;
  if (!me.data) return <div className="page"><Skeleton lines={6} label="Loading Silicon Payments" /></div>;
  return (
    <Shell me={me.data} path={path}>
      <Routes me={me.data} path={path} />
    </Shell>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ToastStackProvider>
      <App />
      <ToastStack label="Notices" />
    </ToastStackProvider>
  </StrictMode>,
);
