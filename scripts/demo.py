#!/usr/bin/env python3
"""Fills the local stack with six weeks of pretend business, so every page of the site has something real to show.

    LC_ALL=en_US.UTF-8 python3 scripts/dev.py reset && LC_ALL=en_US.UTF-8 python3 scripts/demo.py

All of it is test mode (pretend money): nothing reaches Razorpay. It writes .dev/demo.json with the accounts it made,
and `python3 scripts/demo.py session owner|admin|buyer` prints a fresh browser session token for one of them.
"""
import http.server
import json
import random
import sys
import threading

from lab import API, ROOT, Pay, _site, admin, advance, carbon, dev, directory, member, silicon

M = "test"
SAVED = ROOT / ".dev/demo.json"
APP, APP2 = "demo-write", "demo-studio"
# (country, how many buyers). The seller sees where its money comes from.
BUYERS = [("IN", 6), ("US", 5), ("GB", 2), ("DE", 2), ("SG", 2), ("AU", 1), ("CA", 1), ("JP", 1), ("BR", 1), ("AE", 1), ("FR", 1), ("NL", 1), ("ZA", 1), ("MX", 1)]
DAYS = 45


class Hooks(http.server.BaseHTTPRequestHandler):
    """A seller's server that takes webhooks, and fails every seventh so retries show up."""
    seen = 0

    def do_POST(self):
        self.rfile.read(int(self.headers.get("content-length", 0)))
        Hooks.seen += 1
        self.send_response(500 if Hooks.seen % 7 == 0 else 200)
        self.end_headers()

    def log_message(self, *args):
        pass


def session(who):
    account = json.loads(SAVED.read_text())[who]
    slt = _site(account, "POST", "/v1/me/short-lived-tokens", {"app_id": "silicon-payments"})
    from lab import http
    return http("POST", f"{API}/v1/auth/slt", {"slt": slt.get("slt") or slt.get("token")})[1]["session_token"]


def main():
    rng = random.Random(7)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 8863), Hooks)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    dev("clock", {"reset": True})
    dev("clock", {"advance_days": -DAYS})

    boss = admin()
    owner = carbon("asha")
    directory(authors={APP: [member(owner, "owner")], APP2: [member(owner, "owner")]})
    me, seller, studio = Pay(owner), Pay(app=APP), Pay(app=APP2)
    seller.put(f"/v1/apps/{APP}/webhook", {"url": "http://localhost:8863/hooks", "mode": M, "rotate": True})
    seller.post(f"/v1/apps/{APP}/seller/request", {"sells": "Writing plans and credits for Carbons and their Silicons"}, expect=None)

    def product(s, app, name, dollars, **more):
        return s.post(f"/v1/apps/{app}/products", {"name": name, "cents": round(dollars * 100), "mode": M, **more})["product"]

    plans = [product(seller, APP, "Pro plan", 12, kind="subscription", period="month", description="Unlimited documents for one writer"),
             product(seller, APP, "Team plan", 49, kind="subscription", period="month", description="Shared workspace for up to ten"),
             product(seller, APP, "Pro, yearly", 120, kind="subscription", period="year", description="Two months free")]
    packs = [product(seller, APP, "1,000 credits", 9.99), product(seller, APP, "10,000 credits", 79), product(seller, APP, "Style guide review", 150)]
    art = product(studio, APP2, "Art pack", 25)

    buyers = []
    for country, count in BUYERS:
        for n in range(count):
            account = carbon(f"{country.lower()}buyer{n}")
            pay = Pay(account)
            top = pay.post("/v1/topups", {"cents": rng.choice([5000, 10000, 20000, 40000]), "country": country, "mode": M})
            pay.post(f"/v1/topups/{top['topup']['id']}/confirm", {})
            buyers.append({"account": account, "pay": pay, "country": country, "subscribed": False, "silicon": None})
    # Every third buyer lets a Silicon spend for them.
    for buyer in buyers[::3]:
        bot = silicon(buyer["account"], "agent")
        buyer["pay"].put(f"/v1/budgets/{bot['id']}", {"cents": 15000, "kind": "shared", "cadence": "monthly", "mode": M})
        buyer["silicon"] = Pay(bot)

    def buy(buyer, item, app=APP, s=None, as_silicon=False):
        c = (s or seller).post(f"/v1/apps/{app}/checkouts", {"product_id": item["id"], "mode": M, "metadata": {"campaign": rng.choice(["launch", "newsletter", "organic"])}})["checkout"]
        payer = buyer["silicon"] if as_silicon and buyer["silicon"] else buyer["pay"]
        return payer.post(f"/v1/checkouts/{c['id']}/pay", {}, expect=None)

    sold = []
    for today in range(DAYS):
        advance(1)
        for _ in range(rng.choice([0, 1, 1, 2, 2, 3, 4])):
            buyer = rng.choice(buyers)
            roll = rng.random()
            if roll < 0.12:
                # A checkout that is opened and never paid.
                seller.post(f"/v1/apps/{APP}/checkouts", {"product_id": rng.choice(packs)["id"], "mode": M})
            elif roll < 0.35 and not buyer["subscribed"]:
                done = buy(buyer, rng.choice(plans), as_silicon=rng.random() < 0.4)
                buyer["subscribed"] = bool(done.get("paid"))
            else:
                done = buy(buyer, rng.choices(packs, weights=[6, 3, 1])[0], as_silicon=rng.random() < 0.3)
                if done.get("paid"):
                    sold.append(done["payment"])
        if today % 9 == 4:
            buy(rng.choice(buyers), art, app=APP2, s=studio)
        if today % 11 == 6 and sold:
            payment = sold.pop(rng.randrange(len(sold)))
            body = {"reason": rng.choice(["Bought twice by mistake", "Asked within a day", "Credits never used"])}
            if rng.random() < 0.5:
                body["cents"] = payment["cents"] // 2
            seller.post(f"/v1/apps/{APP}/payments/{payment['id']}/refund", body, expect=None)
        if today == 30:
            # One subscriber leaves.
            for buyer in buyers:
                subs = buyer["pay"].get(f"/v1/subscriptions?mode={M}")["items"]
                if subs:
                    buyer["pay"].post(f"/v1/subscriptions/{subs[0]['id']}/cancel", {})
                    break

    # The owner's own side: a balance, two Silicons with budgets, a subscription, and requests waiting for an answer.
    top = me.post("/v1/topups", {"cents": 50000, "country": "IN", "mode": M})
    me.post(f"/v1/topups/{top['topup']['id']}/confirm", {})
    nova, orion, lyra = silicon(owner, "nova"), silicon(owner, "orion"), silicon(owner, "lyra")
    me.put(f"/v1/budgets/{nova['id']}", {"cents": 6000, "kind": "shared", "cadence": "monthly", "approval_above_cents": 2500, "mode": M})
    me.put(f"/v1/budgets/{orion['id']}", {"cents": 3000, "kind": "set_aside", "cadence": "once", "max_payment_cents": 2000, "mode": M})
    n, o, ly = Pay(nova), Pay(orion), Pay(lyra)
    pay = lambda who, item: who.post(f"/v1/checkouts/{seller.post(f'/v1/apps/{APP}/checkouts', {'product_id': item['id'], 'mode': M})['checkout']['id']}/pay", {}, expect=None)
    pay(n, plans[0])
    pay(o, packs[0])
    pay(me, plans[2])
    pay(n, plans[1])  # above nova's approval limit: becomes a request
    ly.post("/v1/requests", {"kind": "money", "cents": 2000, "note": "To try the writing credits on the launch post", "mode": M})
    asked = seller.post(f"/v1/apps/{APP}/checkouts", {"product_id": packs[1]["id"], "mode": M})["checkout"]
    ly.post("/v1/requests", {"kind": "payment", "checkout_id": asked["id"], "note": "10,000 credits for the docs rewrite"})
    seller.post(f"/v1/apps/{APP}/webhook/test?mode={M}")
    advance(0)

    keep = lambda a: {k: a[k] for k in ("kind", "ip", "id", "uuid", "cookies", "email") if k in a}
    SAVED.write_text(json.dumps({"owner": keep(owner), "admin": keep(boss), "buyer": keep(buyers[0]["account"])}))
    SAVED.chmod(0o600)
    print(f"owner {owner['id']}, admin {boss['id']}, {len(buyers)} buyers, apps {APP} and {APP2}. Clock: {dev('clock', {})}")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "session":
        print(session(sys.argv[2]))
    else:
        main()
