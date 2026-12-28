#!/usr/bin/env python3
"""Drives the real `silicon-payments` binary against the local stack as a Carbon, its Silicon and an app author.

    LC_ALL=en_US.UTF-8 python3 scripts/cli_check.py        # after scripts/dev.py api and cargo build

Everything is in test mode (pretend money), so Razorpay is not involved. Exits 1 on the first surprise.
"""
import json
import subprocess
import sys
import tempfile

from lab import API, ROOT, _site, carbon, directory, member, silicon, unique

BIN = ROOT / "target/debug/silicon-payments"
VERBOSE = "-v" in sys.argv


def cli(home, *args, stdin=None, fail=False, env=None):
    """Runs the CLI. Returns parsed JSON when the output is JSON, else the text. `fail=True` expects exit 1 and returns stderr."""
    done = subprocess.run([str(BIN), "--home", home, "--payments-backend-url", API, *args], input=stdin, capture_output=True, text=True, env=env)
    if VERBOSE:
        print(f"$ silicon-payments {' '.join(args)}\n{done.stdout}{done.stderr}")
    if (done.returncode != 0) != fail:
        sys.exit(f"FAIL silicon-payments {' '.join(args)} exited {done.returncode}\n{done.stdout}{done.stderr}")
    text = done.stderr if fail else done.stdout
    try:
        return json.loads(text)
    except ValueError:
        return text


def slt(account):
    token = _site(account, "POST", "/v1/me/short-lived-tokens", {"app_id": "silicon-payments"})
    return token.get("slt") or token.get("token")


def check(what, ok):
    print(("ok    " if ok else "FAIL  ") + what)
    if not ok:
        sys.exit(1)


def main():
    app = "demo-write"
    asha = carbon("asha")
    nova = silicon(asha, "nova")
    directory(authors={app: [member(asha, "owner")]})
    a, n = tempfile.mkdtemp(), tempfile.mkdtemp()

    check("accounts --json gives the app id before signing in", cli(a, "accounts", "--json")["app_id"] == "silicon-payments")
    check("login status says not signed in", cli(a, "login", "status", "--json")["authenticated"] is False)
    check("a command without a session says how to sign in", "silicon-payments login --slt" in cli(a, "balance", fail=True))
    check("login --slt signs the Carbon in", cli(a, "login", "--slt", slt(asha))["account"]["id"] == asha["id"])
    check("login --slt-stdin signs the Silicon in", cli(n, "login", "--slt-stdin", stdin=slt(nova) + "\n")["account"]["id"] == nova["id"])
    status = cli(n, "login", "status", "--json")
    check("login status --json shows who", status["authenticated"] is True and status["account"]["id"] == nova["id"] and status["kind"] == "silicon")
    check("a used token is refused with a reason", "error:" in cli(tempfile.mkdtemp(), "login", "--slt", "slt_used", fail=True))
    check("config home refuses a missing folder", "not a directory" in cli(a, "config", "home", "/no/such/folder", fail=True))
    check("--home must be a directory", "not a directory" in subprocess.run([str(BIN), "--home", "/no/such", "accounts"], capture_output=True, text=True).stderr)
    check("--help is a tree", "budgets" in cli(a, "--help") and "--set-aside" in cli(a, "budgets", "give", "--help"))
    check("docs are bundled", "add-payments" in cli(a, "docs") and "ee" in cli(a, "docs", "fees").lower())

    t = ["--test", "--json"]
    check("a Silicon can't add money", "error" in cli(n, "add-money", "20", *t, fail=True))
    added = cli(a, "add-money", "100", "--country", "IN", *t)
    check("add-money --test adds pretend money at once", added["paid"] is True and cli(a, "balance", *t)["spendable_cents"] == 10000)
    check("a bad amount is refused before any call", "not an amount" in cli(a, "add-money", "12.345", fail=True))
    check("a Silicon with no budget is told so", "no budget" in cli(n, "balance", "--test"))
    asked = cli(n, "requests", "money", "15", "--note", "for the writing plan", *t)
    check("a Silicon asks for money", asked["request"]["status"] == "open")
    answered = cli(a, "requests", "answer", asked["request"]["id"], "give", *t)
    check("the custodian gives it as budget", answered["request"]["status"] == "approved")
    cli(a, "budgets", "give", nova["id"], "40", "--monthly", "--approval-above", "25", *t)
    view = cli(n, "balance", *t)
    check("the Silicon sees its budget", view["view"] == "budget" and view["budget"]["amount_cents"] == 4000 and view["budget"]["cadence"] == "monthly")
    check("budgets list for people", nova["id"] in cli(a, "budgets", "list", "--test"))

    seller = cli(a, "seller", app, *t)
    check("an author sees the app's seller status and fees", "fees" in seller)
    once = cli(a, "products", app, "create", "--name", "100 credits", "--price", "9.99", *t)["product"]
    plan = cli(a, "products", app, "create", "--name", "Pro plan", "--price", "12", "--monthly", *t)["product"]
    check("products are made", once["cents"] == 999 and plan["period"] == "month")
    c1 = cli(a, "checkouts", app, "create", "--product", once["id"], "--metadata", "order=42", *t)
    check("a checkout says how each kind of buyer pays", c1["for_silicons"].startswith("silicon-payments pay ") and "/checkout/" in c1["url"])
    look = cli(n, "checkout", c1["checkout"]["id"], "--json")
    check("the Silicon looks before paying", look["funding"]["covered"] is True and look["always_shown"]["sold_by"] == "Sold by Team of Silicons")
    paid = cli(n, "pay", c1["checkout"]["id"])
    check("the Silicon pays, in words", "Paid $9.99" in paid and "left of your budget" in paid and "Sold by Team of Silicons" in paid)
    check("paying twice is refused", "error" in cli(n, "pay", c1["checkout"]["id"], fail=True))
    c2 = cli(a, "checkouts", app, "create", "--product", plan["id"], *t)["checkout"]["id"]
    sub = cli(n, "pay", c2, "--json")
    check("a subscription starts from the budget", sub["subscription"]["status"] == "active")
    big = cli(a, "checkouts", app, "create", "--name", "Team seat", "--price", "30", *t)["checkout"]["id"]
    held = cli(n, "pay", big)
    check("a payment above the approval limit becomes a request", "request" in held.lower())
    waiting = cli(a, "requests", "list", "--status", "open", *t)["items"]
    check("the custodian sees it and declines", len(waiting) == 1 and cli(a, "requests", "answer", waiting[0]["id"], "decline", "--note", "not now", *t)["request"]["status"] == "declined")

    mine = next(p for p in cli(n, "payments", "list", *t)["items"] if p["cents"] == 999)
    first = next(s for s in cli(a, "sales", app, "list", "--customer", nova["id"], *t)["items"] if s["id"] == mine["id"])
    shown = cli(a, "sales", app, "show", first["id"], "--test")
    check("a sale shows its cost breakdown", "$9.99" in shown and "fee" in shown.lower())
    refund = cli(a, "sales", app, "refund", first["id"], "--amount", "4", "--reason", "half unused", *t)
    check("a part refund goes back at once", refund["refund"]["cents"] == 400)
    check("earnings add up", cli(a, "earnings", app, *t)["pending_cents"] > 0)
    check("analytics has a country breakdown", "by_country" in cli(a, "sales", app, "analytics", *t))
    check("subscribers are listed", any(x["id"] == sub["subscription"]["id"] for x in cli(a, "subscribers", app, "list", "--status", "active", *t)["items"]))
    mine = cli(n, "subscriptions", "list", *t)["items"]
    check("the Silicon cancels its subscription", cli(n, "subscriptions", "cancel", mine[0]["id"], *t)["subscription"]["cancel_at_period_end"] is True)
    check("history for people", "100 credits" in cli(n, "history", "--test") or "$9.99" in cli(n, "history", "--test"))
    check("payments list", len(cli(n, "payments", "list", *t)["items"]) == 2)
    check("webhook set shows the secret once", cli(a, "webhooks", app, "set", f"http://localhost:8852/hook-{unique()}", *t)["secret"].startswith("whsec_"))
    check("a stranger's app is refused", "not an author" in cli(n, "products", app, "list", fail=True))
    check("report reaches Team of Silicons", "report" in json.dumps(cli(n, "report", "cli_check: nothing is wrong", "--pr", "https://github.com/teamofsilicons/silicon-payments/pull/1", "--json")))
    cli(a, "config", "mode", "test")
    check("config mode test becomes the default", cli(a, "balance", "--json")["spendable_cents"] > 0)
    check("logout forgets the session", cli(n, "logout", "--json") is not None and cli(n, "login", "status", "--json")["authenticated"] is False)
    print("CLI: all good")


if __name__ == "__main__":
    main()
