// The docs, from the same files the CLI bundles (../docs). Instructive pages first, then the ones that explain why.
import { useEffect, useMemo } from "react";
import { ArrowLeft, ArrowRight, BookOpen, Lightbulb, ListChecks, ScrollText } from "lucide-react";
import { Marked } from "marked";
import { AppShell } from "@teamofsilicons/silicon-ui/app-shell";
import { ButtonLink } from "@teamofsilicons/silicon-ui/button-link";
import { CopyButton } from "@teamofsilicons/silicon-ui/copy-button";
import { NavItem, NavList, NavSection } from "@teamofsilicons/silicon-ui/nav-list";
import "./docs.css";
import { signInUrl } from "./api";
import { Brand, useTitle } from "./ui";

const files = import.meta.glob("../../docs/*.md", { query: "?raw", import: "default", eager: true }) as Record<string, string>;
const pages = Object.fromEntries(Object.entries(files).map(([path, text]) => [path.split("/").pop()!.replace(/\.md$/, ""), text]));
const HOW_TO = ["add-payments-to-an-app", "sell-a-subscription", "how-a-silicon-pays", "give-a-silicon-a-budget", "ask-for-a-payout", "orgs"];
const EXPLAINED = ["why-it-works-this-way", "fees", "webhooks", "errors", "api", "cli"];
/** These have addresses of their own, like /terms, where people and Razorpay look for them. */
export const POLICIES = ["terms", "privacy", "refunds", "shipping", "contact"];
const ORDER = ["README", ...HOW_TO, ...EXPLAINED, ...POLICIES];
const title = (page: string) => (page === "README" ? "Start here" : (pages[page]?.match(/^#\s+(.+)$/m)?.[1] ?? page));
const href = (page: string) => (page === "README" ? "/docs" : POLICIES.includes(page) ? `/${page}` : `/docs/${page}`);

// A heading's id is the one GitHub gives it, so `errors.md#checkouts` works there and here.
const slug = (text: string) => text.toLowerCase().replace(/[^\w\s-]/g, "").trim().replace(/\s/g, "-");
const marked = new Marked({ renderer: { heading({ tokens, depth, text }) { return `<h${depth} id="${slug(text)}">${this.parser.parseInline(tokens)}</h${depth}>`; } } });

/** A page as pieces: its words as HTML, and each code block apart so it can have a copy button.
 *  Links between the markdown files become links between these pages. The docs are ours, so their HTML is trusted. */
function pieces(text: string): { code?: string; html?: string }[] {
  const all: { code?: string; html?: string }[] = [];
  let words: ReturnType<typeof marked.lexer>[number][] = [];
  const flush = () => {
    if (words.length) all.push({ html: marked.parser(words).replace(/href="(?:\.\/)?([\w-]+)\.md(#[\w-]+)?"/g, (_, name, hash = "") => `href="${href(name)}${hash}"`) });
    words = [];
  };
  for (const token of marked.lexer(text)) {
    if (token.type !== "code") { words.push(token); continue; }
    flush();
    all.push({ code: token.text });
  }
  flush();
  return all;
}

export function Docs({ page, signedIn }: { page: string; signedIn?: boolean }) {
  const text = pages[page];
  const parts = useMemo(() => (text ? pieces(text) : []), [text]);
  useTitle(text ? title(page) : "Docs");
  useEffect(() => { document.getElementById(location.hash.slice(1))?.scrollIntoView(); }, [page]);
  const at = ORDER.indexOf(page);
  const item = (name: string) => <NavItem key={name} href={href(name)} active={name === page} icon={name === "README" ? <BookOpen /> : undefined}>{title(name)}</NavItem>;
  return (
    <AppShell
      brand={<Brand />}
      mainId="page"
      storageKey="silicon-payments:sidebar:2"
      steps={[200, 248, 296]}
      nav={
        // Folded to icons, the sidebar leaves out what has none. Unfolded, docs.css keeps them away: there the words say it.
        <NavList label="Docs" className="sideNav docsNav">
          {item("README")}
          <NavSection label="How to" icon={<ListChecks />}>{HOW_TO.map(item)}</NavSection>
          <NavSection label="How it works, and why" icon={<Lightbulb />}>{EXPLAINED.map(item)}</NavSection>
          <NavSection label="Policies" icon={<ScrollText />}>{POLICIES.map(item)}</NavSection>
        </NavList>
      }
      account={signedIn === undefined ? null : <ButtonLink href={signedIn ? "/" : signInUrl("/")} variant="secondary" size="sm" className="docsHome">{signedIn ? "Your Balance" : "Sign In"}</ButtonLink>}
    >
      <div className="docsPage">
        {text ? (
          <article key={page} className="prose">
            {parts.map((part, i) => part.code == null
              ? <div key={i} dangerouslySetInnerHTML={{ __html: part.html! }} />
              : <div key={i} className="docsCode"><pre tabIndex={0}><code>{part.code}</code></pre><CopyButton value={part.code} label="Copy code" iconOnly variant="plain" /></div>)}
          </article>
        ) : <article className="prose"><h1>No such page</h1><p>Start from <a href="/docs">the docs’ first page</a>.</p></article>}
        {text ? (
          <nav className="docsNext" aria-label="Previous and next page">
            {at > 0 ? <a href={href(ORDER[at - 1])} rel="prev"><span><ArrowLeft size={14} aria-hidden /> Previous</span>{title(ORDER[at - 1])}</a> : null}
            {at < ORDER.length - 1 ? <a href={href(ORDER[at + 1])} rel="next"><span>Next <ArrowRight size={14} aria-hidden /></span>{title(ORDER[at + 1])}</a> : null}
          </nav>
        ) : null}
      </div>
    </AppShell>
  );
}
