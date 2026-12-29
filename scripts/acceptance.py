#!/usr/bin/env python3
"""Tries every kind of transaction and the awkward cases, against the local stack and Razorpay's test mode.

    python3 scripts/dev.py reset        # an empty database, so fee tiers start from zero
    python3 scripts/acceptance.py       # everything
    python3 scripts/acceptance.py topups purchases   # only some sections

Real money paths (top-ups, refunds to the payment method, mandates) go through Razorpay's test mode.
Rules that don't touch a payment method use Silicon Payments' own test mode, where money is pretend.
Results are written to .dev/acceptance.json.
"""
import hashlib
import hmac
import json
import os
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from lab import *

RESULTS, SECTIONS = [], {}
NOW = {"section": ""}


def check(name, ok, detail=""):
    RESULTS.append({"section": NOW["section"], "name": name, "ok": bool(ok), "detail": str(detail)[:400]})
    print(f"  {'PASS' if ok else 'FAIL'}  {name}" + (f"   <- {str(detail)[:300]}" if not ok else ""))
    return ok


def skip(name, why):
    RESULTS.append({"section": NOW["section"], "name": name, "ok": True, "skipped": True, "detail": why})
    print(f"  SKIP  {name}   <- {why}")


def code(answer):
    return (answer or {}).get("error", {}).get("code") if isinstance(answer, dict) else None


def refused(name, answer, wanted):
    return check(name, code(answer) in (wanted if isinstance(wanted, tuple) else (wanted,)), f"expected {wanted}, got {json.dumps(answer)[:300]}")


def section(fn):
    SECTIONS[fn.__name__] = fn
    return fn


def seller(app="demo-write"):
    """A seller app that is approved and has accepted the seller agreement."""
    s = Pay(app=app)
    if not s.get(f"/v1/apps/{app}/seller")["can_take_real_money"]:
        s.post(f"/v1/apps/{app}/seller/request", {"sells": "Writing credits and plans"}, expect=None)
        ADMIN.post(f"/v1/admin/sellers/{app}/approve", {"reason": "Known team app"})
        s.post(f"/v1/apps/{app}/seller/agreement", {"accept": True})
    return s


def product(s, app, name, cents, mode="live", **more):
    return s.post(f"/v1/apps/{app}/products", {"name": name, "cents": cents, "mode": mode, **more})["product"]


def checkout(s, app, mode="live", **body):
    return s.post(f"/v1/apps/{app}/checkouts", {"mode": mode, **body})["checkout"]


def sold(s, app, payment):
    """A sale as its seller sees it: with the fee and what it earned. The buyer's answers leave those out."""
    return s.get(f"/v1/apps/{app}/payments/{payment['id']}")["payment"]


def cost_of(topup):
    """A top-up as Team of Silicons sees it: with what Razorpay charged for it. The buyer's answers leave that out."""
    return next(t for t in ADMIN.get("/v1/admin/list/topups")["items"] if t["id"] == topup["id"])


def balance(p, mode="live"):
    return p.get(f"/v1/balance?mode={mode}")


def test_money(p, cents):
    """Pretend money in test mode: no payment method involved."""
    top = p.post("/v1/topups", {"cents": cents, "country": "IN", "mode": "test"})
    return p.post(f"/v1/topups/{top['topup']['id']}/confirm", {})


# ---------------------------------------------------------------- who is signed in

@section
def accounts():
    M = "test"
    a, b = carbon("uma"), carbon("vik")
    p, q = Pay(a), Pay(b)
    bot = silicon(a, "pixel")
    Pay(bot)  # signing in is how an account shares its name and photo with an app
    p.put(f"/v1/budgets/{bot['id']}", {"cents": 500, "mode": M})
    shown = p.get(f"/v1/budgets?mode={M}")["items"][0]
    check("A Silicon keeps the name and photo it signed in with after its custodian looks it up", shown["holder_name"] == "Pixel" and shown["holder_pfp"], shown)
    quiet, gone = silicon(a, "mute"), silicon(a, "gone")  # Mute never signs in to Silicon Payments
    Pay(gone)
    delete_silicon(a, gone)
    waiting = p.get(f"/v1/budgets?mode={M}")["without_budget"]
    check("A Carbon is offered every Silicon of theirs, also one that never signed in here, and not one they deleted",
        [(x["holder_id"], x["holder_name"]) for x in waiting] == [(quiet["id"], "Mute")], waiting)
    check("A Carbon is not offered someone else's Silicons", q.get(f"/v1/budgets?mode={M}")["without_budget"] == [])
    people = p.get(f"/v1/people?ids={bot['id']},{b['id']}")["items"]
    check("The names for the ids on a page come in one call: ids, name and photo, nothing else",
        sorted(x["id"] for x in people) == sorted([bot["id"], b["id"]]) and all(set(x) == {"id", "uuid", "display_name", "pfp_url"} for x in people), people)

    first, second = p.auth.split(" ", 1)[1], q.auth.split(" ", 1)[1]
    browser = lambda current, rest="": {"cookie": f"sp_session={current}; sp_accounts={rest}", "origin": PAGES}
    status, listed, _ = http("GET", f"{API}/v1/auth/accounts", headers=browser(first, second))
    check("The other account signed in on the browser is listed", status == 200 and [x["id"] for x in listed["accounts"]] == [b["id"]], listed)
    status, _, got = http("POST", f"{API}/v1/auth/switch", {"account_uuid": b["uuid"]}, browser(first, second))
    cookies = dict(line.split(";")[0].split("=", 1) for line in got.get_all("set-cookie") or [])
    check("Switching makes the other account the current one and keeps the first signed in", status == 200 and cookies == {"sp_session": second, "sp_accounts": first}, status)
    status, answer, _ = http("POST", f"{API}/v1/auth/switch", {"account_uuid": b["uuid"]}, browser(first))
    refused("An account that is not signed in on the browser can't be switched to", answer, "sign_in_ended")
    http("POST", f"{API}/v1/auth/logout", {}, browser(second, first))
    ended = [http("GET", f"{API}/v1/balance?mode={M}", headers={"authorization": f"Bearer {t}"})[0] for t in (first, second)]
    check("Signing out ends every account on the browser", ended == [401, 401], ended)


# ---------------------------------------------------------------- top-ups

@section
def topups():
    a = carbon("asha")
    p = Pay(a)
    q = p.get("/v1/quote?cents=1000&country=IN")
    check("India quote is in rupees with 18% GST on top", q["currency"] == "INR" and abs(q["tax_minor"] * 100 / (q["paid_minor"] - q["tax_minor"]) - 18) < 0.01, q)
    q = p.get("/v1/quote?cents=1000&country=US")
    check("US quote is in dollars, no tax", q["currency"] == "USD" and q["paid_minor"] == 1000 and q["tax_minor"] == 0, q)
    q = p.get("/v1/quote?cents=1000&country=DE")
    check("Germany quote is in euros", q["currency"] == "EUR", q)
    q = p.get("/v1/quote?cents=1000&country=BR")
    check("A country Razorpay has no currency for falls back to dollars", q["currency"] == "USD", q)

    refused("Less than $1 can't be added", p.post("/v1/topups", {"cents": 99, "country": "IN"}, expect=None), "invalid_input")
    refused("A top-up needs an Idempotency-Key", http("POST", f"{API}/v1/topups", {"cents": 1000, "country": "IN"}, {"authorization": p.auth})[1], "idempotency_key_required")

    top = p.post("/v1/topups", {"cents": 1000, "country": "IN"}, key="same-key-1")
    again = p.post("/v1/topups", {"cents": 1000, "country": "IN"}, key="same-key-1")
    check("The same Idempotency-Key gives the same top-up, not a second one", again["topup"]["id"] == top["topup"]["id"] and p.replayed, again["topup"]["id"])
    refused("The same key with a different amount is refused", p.post("/v1/topups", {"cents": 2000, "country": "IN"}, key="same-key-1", expect=None), "idempotency_key_reused")

    order = top["razorpay"]
    refused("Confirming before paying adds nothing", p.post(f"/v1/topups/{top['topup']['id']}/confirm", {"razorpay_payment_id": "pay_doesnotexist", "razorpay_signature": "00"}, expect=None), "invalid_signature")
    paid = razorpay_pay(order["order_id"], order["amount"], order["currency"])
    refused("A forged signature adds nothing", p.post(f"/v1/topups/{top['topup']['id']}/confirm", {"razorpay_payment_id": paid["razorpay_payment_id"], "razorpay_signature": "ab" * 32}, expect=None), "invalid_signature")
    check("Nothing was added yet", balance(p)["total_cents"] == 0)
    done = p.post(f"/v1/topups/{top['topup']['id']}/confirm", {"razorpay_payment_id": paid["razorpay_payment_id"], "razorpay_signature": paid["razorpay_signature"]})
    check("A paid UPI top-up of $10 adds exactly $10", done["paid"] and balance(p)["total_cents"] == 1000, done)
    check("The buyer isn't shown what the top-up cost Team of Silicons", not {"rzp_fee_paise", "cost_cents", "fx_loss_cents"} & set(done["topup"]), done["topup"])
    t = cost_of(done["topup"])
    # Razorpay rounds its 2% and the GST on it to a paisa each, so the total can be a paisa or two off 2.36%.
    check("Razorpay's fee on it is recorded (2% + 18% GST on that fee)", abs(t["rzp_fee_paise"] - t["paid_minor"] * 0.0236) < 2 and t["cost_cents"] > 0, (t["rzp_fee_paise"], t["paid_minor"]))
    twice = p.post(f"/v1/topups/{t['id']}/confirm", {"razorpay_payment_id": paid["razorpay_payment_id"], "razorpay_signature": paid["razorpay_signature"]})
    check("Confirming twice adds the money once", twice["newly_added"] is False and balance(p)["total_cents"] == 1000, twice)

    # Someone else's payment can't pay my top-up.
    other = p.post("/v1/topups", {"cents": 500, "country": "IN"})
    refused("A payment for one top-up can't confirm another", p.post(f"/v1/topups/{other['topup']['id']}/confirm",
        {"razorpay_payment_id": paid["razorpay_payment_id"], "razorpay_signature": paid["razorpay_signature"]}, expect=None), "invalid_signature")

    failed = p.finish(p.post("/v1/topups", {"cents": 700, "country": "IN"}), succeed=False)
    check("A failed UPI payment adds nothing", "failed" in failed and balance(p)["total_cents"] == 1000, failed)

    # The confirmation never reaches us (the tab was closed): the check endpoint and the worker both recover it.
    lost = p.post("/v1/topups", {"cents": 300, "country": "IN"})
    razorpay_pay(lost["razorpay"]["order_id"], lost["razorpay"]["amount"], "INR")
    found = p.post(f"/v1/topups/{lost['topup']['id']}/check")
    check("A payment whose confirmation was lost is found and added", found["paid"] and balance(p)["total_cents"] == 1300, found)

    # Razorpay's webhook does the same, and only when its signature is right.
    hooked = p.post("/v1/topups", {"cents": 200, "country": "IN"})
    pay = razorpay_pay(hooked["razorpay"]["order_id"], hooked["razorpay"]["amount"], "INR")
    event = json.dumps({"event": "payment.captured", "payload": {"payment": {"entity": {"id": pay["razorpay_payment_id"], "order_id": hooked["razorpay"]["order_id"]}}}})
    bad = http("POST", f"{API}/v1/razorpay/webhook", headers={"x-razorpay-signature": "00", "x-razorpay-event-id": "evt_bad", "content-type": "application/json"}, body=json.loads(event))
    check("A Razorpay webhook with a wrong signature is refused", bad[0] in (400, 401, 403), bad[:2])
    raw = event.encode()
    sig = hmac.new(RUNTIME["razorpay_webhook_secret"].encode(), raw, hashlib.sha256).hexdigest()
    for attempt in (1, 2):
        request = urllib.request.Request(f"{API}/v1/razorpay/webhook", data=raw, method="POST",
            headers={"x-razorpay-signature": sig, "x-razorpay-event-id": "evt_" + hooked["topup"]["id"], "content-type": "application/json"})
        with urllib.request.urlopen(request) as response:
            status = response.status
    check("A signed Razorpay webhook adds the money, and a repeat of it adds nothing more", status == 200 and balance(p)["total_cents"] == 1500, balance(p)["total_cents"])

    for method in ("netbanking", "visa_in", "mastercard_in"):
        r = p.add_money(1000, method=method)
        check(f"India top-up by {method}", r.get("paid") and r["topup"]["method"] in ("netbanking", "card"), r)
    check("All of it is in the balance", balance(p)["total_cents"] == 4500, balance(p)["total_cents"])
    r = p.add_money(1000, method="visa_in", succeed=False)
    check("A declined card adds nothing", "failed" in r and balance(p)["total_cents"] == 4500, r)

    u = Pay(carbon("uma"))
    r = u.add_money(2500, country="US", method="visa_intl")
    t = r.get("topup", {})
    check("A US buyer pays $25.00 in dollars by an international card and gets $25", r.get("paid") and t["currency"] == "USD" and t["paid_minor"] == 2500 and t["international"], r)
    t = cost_of(t) if t else t
    check("The cost of that card and of Razorpay's exchange rate is recorded", t.get("cost_cents", 0) > 0 and t.get("fx_loss_cents") is not None, t)
    e = Pay(carbon("emil"))
    r = e.add_money(2500, country="DE", method="visa_intl")
    check("A German buyer pays in euros", r.get("paid") and r["topup"]["currency"] == "EUR", r)

    s = silicon(a, "nova")
    refused("A Silicon can't add money", Pay(s).post("/v1/topups", {"cents": 1000, "country": "IN"}, expect=None), "carbon_only")
    history = p.get("/v1/history")["items"]
    check("Every top-up is in the history, newest first", [h["kind"] for h in history].count("topup") == 6 and history[0]["at"] >= history[-1]["at"], [h["kind"] for h in history])


# ---------------------------------------------------------------- purchases

@section
def purchases():
    s = seller()
    a = carbon("bela")
    p = Pay(a)
    prod = product(s, "demo-write", "100 credits", 400)
    c = checkout(s, "demo-write", product_id=prod["id"], customer=a["uuid"], success_url="http://localhost:8853/thanks")
    anonymous = http("GET", f"{API}/v1/checkouts/{c['id']}")[1]
    check("A checkout shows the seller's brand and always says who sells and how it is paid, even signed out",
        anonymous["always_shown"] == {"paid_with": "Paid with your Silicon Balance", "sold_by": "Sold by Team of Silicons"} and anonymous["seller"]["name"] and not anonymous["funding"]["signed_in"], anonymous)
    mine = p.get(f"/v1/checkouts/{c['id']}")["funding"]
    check("With an empty balance the checkout says how much is missing", mine["short_cents"] == 400 and not mine["covered"], mine)
    refused("Paying with too little balance is refused, and nothing is taken", p.post(f"/v1/checkouts/{c['id']}/pay", expect=None), "not_enough_balance")

    # Money is only taken for a checkout that can then be paid.
    stranger = Pay(carbon("tara"))
    named = checkout(s, "demo-write", mode="test", name="For one person", cents=400, customer=a["id"])
    refused("Adding money at a checkout made for someone else is refused before anything is taken",
        stranger.post("/v1/topups", {"checkout_id": named["id"], "country": "IN"}, expect=None), "checkout_for_someone_else")
    check("...so their balance is as it was", balance(stranger, "test")["total_cents"] == 0)

    # Paying at checkout: the missing money is added, goes into the balance, and goes to the app, in one step.
    top = p.post("/v1/topups", {"checkout_id": c["id"], "country": "IN"})
    check("The top-up at checkout is for exactly what is missing", top["topup"]["cents"] == 400 and top["topup"]["purpose"] == "checkout", top["topup"])
    done = p.finish(top)
    check("Paying at checkout pays the app in the same step", done.get("paid") and done.get("checkout", {}).get("paid") is True and balance(p)["total_cents"] == 0, done)
    pay = done["checkout"]["payment"]
    check("The buyer isn't shown the fee or what the seller earned", not {"fee_cents", "fee_bps", "earning_cents"} & set(pay), pay)
    pay = sold(s, "demo-write", pay)
    check("A buyer in India pays the 2.5% fee tier: $4.00 sale, 10 cents fee, $3.90 to the seller", (pay["fee_bps"], pay["fee_cents"], pay["earning_cents"]) == (250, 10, 390), pay)
    refused("A checkout can't be paid twice", p.post(f"/v1/checkouts/{c['id']}/pay", expect=None), "checkout_already_paid")

    receipt = p.get(f"/v1/payments/{pay['id']}")
    check("The buyer's receipt says Sold by Team of Silicons and does not show the fee", receipt["receipt"]["sold_by"] == "Sold by Team of Silicons" and "fee_cents" not in receipt["payment"], receipt)
    detail = s.get(f"/v1/apps/demo-write/payments/{pay['id']}")
    check("The seller sees the cost breakdown of the sale", [b["cents"] for b in detail["breakdown"][:3]] == [400, -10, 390], detail["breakdown"])
    b = Pay(carbon("bob"))
    refused("Another account can't read the receipt", b.get(f"/v1/payments/{pay['id']}", expect=None), "payment_not_found")

    # From the balance, when there is enough.
    p.add_money(2000)
    c2 = checkout(s, "demo-write", name="Custom report", cents=1250, customer=a["uuid"])
    done = p.post(f"/v1/checkouts/{c2['id']}/pay")
    check("A checkout without a product (a custom amount) is paid from the balance", done["paid"] and done["balance_cents"] == 750 and sold(s, "demo-write", done["payment"])["fee_cents"] == 31, done)
    refused("...and paying it again is refused, with nothing charged", p.post(f"/v1/checkouts/{c2['id']}/pay", expect=None), "checkout_already_paid")
    check("...the balance is unchanged", balance(p)["total_cents"] == 750)

    # Topping up more than is missing leaves the rest in the balance.
    c3 = checkout(s, "demo-write", name="Big pack", cents=1500, customer=a["uuid"])
    done = p.finish(p.post("/v1/topups", {"checkout_id": c3["id"], "cents": 2000, "country": "IN"}))
    check("Adding more than is missing pays the app and keeps the rest", done["checkout"]["paid"] and balance(p)["total_cents"] == 750 + 2000 - 1500, balance(p))

    # A checkout made for one customer can't be paid by another.
    c4 = checkout(s, "demo-write", name="Only for Bela", cents=500, customer=a["uuid"])
    b.add_money(1000)
    refused("A checkout made for one account can't be paid by another", b.post(f"/v1/checkouts/{c4['id']}/pay", expect=None), "checkout_for_someone_else")
    c5 = checkout(s, "demo-write", name="For anyone", cents=500)
    check("A checkout with no customer can be paid by whoever opens it", b.post(f"/v1/checkouts/{c5['id']}/pay")["paid"])

    refused("A price of nothing is refused", s.post("/v1/apps/demo-write/checkouts", {"name": "Free", "cents": 0}, expect=None), "invalid_input")
    refused("A product's price can't be changed", s.patch(f"/v1/apps/demo-write/products/{prod['id']}", {"cents": 500}, expect=None), "price_is_fixed")
    s.patch(f"/v1/apps/demo-write/products/{prod['id']}", {"active": False})
    refused("A product that is no longer sold can't get a new checkout", s.post("/v1/apps/demo-write/checkouts", {"product_id": prod["id"]}, expect=None), "product_inactive")

    # Checkouts expire after a day.
    c6 = checkout(s, "demo-write", name="Slow", cents=500, customer=a["uuid"])
    advance(2)
    refused("A checkout expires after a day", p.post(f"/v1/checkouts/{c6['id']}/pay", expect=None), "checkout_expired")
    dev("clock", {"reset": True})

    # A buyer outside India pays the 5% tier.
    u = Pay(carbon("uma"))
    u.add_money(2500, country="US", method="visa_intl")
    c7 = checkout(s, "demo-write", name="Pro pack", cents=2000)
    done = u.post(f"/v1/checkouts/{c7['id']}/pay")
    pay7 = sold(s, "demo-write", done["payment"])
    check("A buyer outside India pays the 5% fee tier: $20.00 sale, $1.00 fee", (pay7["fee_bps"], pay7["fee_cents"]) == (500, 100), pay7)

    # A seller that was never approved only works in test mode.
    studio = Pay(app="demo-studio")
    refused("A seller that isn't approved can't make a real checkout", studio.post("/v1/apps/demo-studio/checkouts", {"name": "Art", "cents": 500, "mode": "live"}, expect=None), "seller_not_approved")
    t = checkout(studio, "demo-studio", mode="test", name="Art", cents=500)
    test_money(u, 1000)
    done = u.post(f"/v1/checkouts/{t['id']}/pay")
    check("...but test mode works without approval, with pretend money", done["paid"] and done["payment"]["mode"] == "test" and balance(u)["total_cents"] == 500, done)
    check("Test money and real money never mix", balance(u, "test")["total_cents"] == 500 and balance(u)["total_cents"] == 500, (balance(u, "test"), balance(u)))


# ---------------------------------------------------------------- Silicons, budgets, limits

def budget_of(p, holder, mode="test"):
    return next((b for b in p.get(f"/v1/budgets?mode={mode}")["items"] if b["holder"] == holder["uuid"]), None)


@section
def budgets():
    M = "test"
    s = seller()
    a = carbon("cara")
    p = Pay(a)
    nova, orion = silicon(a, "nova"), silicon(a, "orion")
    n, o = Pay(nova), Pay(orion)
    test_money(p, 10000)

    def buy(who, cents, name="Tokens", expect=None):
        c = checkout(s, "demo-write", mode=M, name=name, cents=cents)
        return who.post(f"/v1/checkouts/{c['id']}/pay", expect=expect), c

    out, _ = buy(n, 500)
    refused("A Silicon with no budget can't spend its custodian's balance", out, "no_budget")
    refused("A Silicon can't give itself a budget", n.put(f"/v1/budgets/{nova['id']}", {"cents": 5000, "mode": M}, expect=None), "carbon_only")

    given = p.put(f"/v1/budgets/{nova['id']}", {"cents": 2000, "mode": M})
    check("A shared budget is only a limit: the balance does not move", balance(p, M)["spendable_cents"] == 10000 and given["budget"]["kind"] == "shared", given)
    view = balance(n, M)
    check("The Silicon sees its budget, not its custodian's balance", view["view"] == "budget" and view["budget_left_cents"] == 2000 and "total_cents" not in view, view)
    out, _ = buy(n, 500)
    check("A Silicon pays from a shared budget: budget and balance both go down", out.get("paid") and out["budget_left_cents"] == 1500 and balance(p, M)["total_cents"] == 9500, out)
    check("The sale records that a Silicon bought it, and who paid", out["payment"]["buyer_kind"] == "silicon" and out["payment"]["buyer"] == nova["uuid"], out.get("payment"))
    out, _ = buy(n, 1600)
    refused("A Silicon can't spend more than is left of its budget", out, "not_enough_budget")

    # Set aside: the money leaves the spendable balance and waits for the Silicon.
    p.put(f"/v1/budgets/{orion['id']}", {"cents": 3000, "kind": "set_aside", "mode": M})
    b = balance(p, M)
    check("Set aside money leaves the spendable balance and is shown apart", b["spendable_cents"] == 6500 and b["total_cents"] == 9500 and b["set_aside"][0]["cents"] == 3000, b)
    out, _ = buy(o, 1000)
    check("Spending set aside money doesn't touch the rest of the balance", out.get("paid") and balance(p, M)["spendable_cents"] == 6500 and out["budget_left_cents"] == 2000, out)
    refused("Setting aside more than the balance has is refused", p.put(f"/v1/budgets/{nova['id']}", {"cents": 50000, "kind": "set_aside", "mode": M}, expect=None), "not_enough_balance")
    back = p.post(f"/v1/budgets/{orion['id']}/take-back", {"mode": M})
    check("Take back returns what is left of a set aside budget", balance(p, M)["spendable_cents"] == 8500 and budget_of(p, orion)["held_cents"] == 0, back)

    # A shared budget bigger than the balance still can't spend what isn't there.
    p.put(f"/v1/budgets/{nova['id']}", {"cents": 50000, "mode": M})
    out, _ = buy(n, 9000)
    refused("A shared budget can't spend more than the balance holds", out, "not_enough_balance")

    p.post(f"/v1/budgets/{nova['id']}/pause", {"mode": M})
    out, _ = buy(n, 100)
    refused("A paused budget can't spend", out, "budget_paused")
    p.post(f"/v1/budgets/{nova['id']}/resume", {"mode": M})

    # Limits.
    p.put(f"/v1/budgets/{nova['id']}", {"cents": 5000, "max_payment_cents": 1000, "approval_above_cents": 300, "mode": M})
    out, _ = buy(n, 1200)
    refused("A payment over the most-in-one-payment limit is refused", out, "over_limit")
    out, c = buy(n, 400, name="Needs a yes")
    check("A payment above the approval limit becomes a request instead of a payment", out.get("needs_approval") and out["paid"] is False and out["request"]["status"] == "open", out)
    requests = p.get(f"/v1/requests?mode={M}&status=open")["items"]
    check("The custodian sees the request with what it is for", len(requests) == 1 and requests[0]["checkout"]["name"] == "Needs a yes" and requests[0]["cents"] == 400, requests)
    again = n.post(f"/v1/checkouts/{c['id']}/pay", {}, expect=None)
    asked = n.post("/v1/requests", {"kind": "payment", "checkout_id": c["id"], "note": "Needed today"})
    waiting = p.get(f"/v1/requests?mode={M}&status=open")["items"]
    check("Asking again for the same thing keeps one request, with the newest reason",
        len(waiting) == 1 and again["request"]["id"] == asked["request"]["id"] == requests[0]["id"] and waiting[0]["note"] == "Needed today", waiting)
    check("In test mode nobody is told an email was sent", "email" not in asked["next"], asked["next"])
    began, seen = time.time(), []
    looks = [threading.Thread(target=lambda: seen.append(p.get(f"/v1/budgets?mode={M}", expect=None))) for _ in range(30)]
    for look in looks:
        look.start()
    for look in looks:
        look.join()
    check("Thirty looks at the budgets at once are all answered, and soon", len(seen) == 30 and all("items" in x for x in seen) and time.time() - began < 10,
        (time.time() - began, [x for x in seen if "items" not in x][:2]))
    refused("A Silicon can't answer its own request", n.post(f"/v1/requests/{requests[0]['id']}/answer", {"answer": "approve"}, expect=None), "carbon_only")
    left_before = budget_of(p, nova)["amount_cents"] - budget_of(p, nova)["spent_cents"]
    ok = p.post(f"/v1/requests/{requests[0]['id']}/answer", {"answer": "approve", "note": "Go ahead"})
    check("Approve pays it from the Silicon's own budget", ok["result"]["paid"] and budget_of(p, nova)["amount_cents"] - budget_of(p, nova)["spent_cents"] == left_before - 400, ok)
    refused("An answered request can't be answered again", p.post(f"/v1/requests/{requests[0]['id']}/answer", {"answer": "decline"}, expect=None), "request_closed")

    # Buy for me / give me the money / decline.
    lyra = silicon(a, "lyra")
    l = Pay(lyra)
    c = checkout(s, "demo-write", mode=M, name="Research pack", cents=700)
    r = l.post("/v1/requests", {"kind": "payment", "checkout_id": c["id"], "note": "For the report"})["request"]
    before = balance(p, M)["total_cents"]
    done = p.post(f"/v1/requests/{r['id']}/answer", {"answer": "buy"})
    check("Buy pays from the custodian's balance for a Silicon that has no budget", done["result"]["paid"] and balance(p, M)["total_cents"] == before - 700 and done["result"]["payment"]["buyer"] == lyra["uuid"], done)
    r = l.post("/v1/requests", {"kind": "money", "cents": 1500, "note": "For next week", "mode": M})["request"]
    done = p.post(f"/v1/requests/{r['id']}/answer", {"answer": "give"})
    check("Give turns a request for money into budget", done["result"]["left_cents"] == 1500 and balance(l, M)["budget_left_cents"] == 1500, done)
    r = l.post("/v1/requests", {"kind": "money", "cents": 99900, "mode": M})["request"]
    done = p.post(f"/v1/requests/{r['id']}/answer", {"answer": "decline", "note": "Too much"})
    check("Decline changes nothing", done["request"]["status"] == "declined" and balance(l, M)["budget_left_cents"] == 1500, done)
    r = l.post("/v1/requests", {"kind": "money", "cents": 500, "mode": M})["request"]
    advance(15)
    closed = [x for x in p.get(f"/v1/requests?mode={M}")["items"] if x["id"] == r["id"]][0]
    check("A request nobody answers closes after 2 weeks", closed["status"] == "closed", closed)
    dev("clock", {"reset": True})
    refused("A Carbon has no one to ask: requests are for budget holders", p.post("/v1/requests", {"kind": "money", "cents": 500, "mode": M}, expect=None), "not_a_budget_holder")

    # Passing budget between Silicons is off unless the custodian turns it on.
    refused("Passing budget is off by default", l.post("/v1/budget/pass", {"to": orion["id"], "cents": 300, "mode": M}, expect=None), "passing_not_allowed")
    p.patch("/v1/limits", {"allow_passing": True, "mode": M})
    passed = l.post("/v1/budget/pass", {"to": orion["id"], "cents": 300, "mode": M})
    check("With passing on, a Silicon passes budget to another Silicon of the same custodian", balance(l, M)["budget_left_cents"] == 1200 and balance(o, M)["budget_left_cents"] >= 300, passed)
    z = carbon("zed")
    stranger = silicon(z, "vega")
    refused("...but never to a Silicon of another custodian", l.post("/v1/budget/pass", {"to": stranger["id"], "cents": 100, "mode": M}, expect=None), "not_same_custodian")
    refused("A Carbon can't give budget to someone else's Silicon", p.put(f"/v1/budgets/{stranger['id']}", {"cents": 500, "mode": M}, expect=None), "not_your_silicon")
    refused("A Carbon can't send balance to another Carbon", p.put(f"/v1/budgets/{z['id']}", {"cents": 500, "mode": M}, expect=None), "not_your_silicon")
    refused("A stranger can't change this Carbon's budgets", Pay(z).post(f"/v1/budgets/{nova['id']}/pause", {"mode": M}, expect=None), "no_budget")
    check("...and the budget is untouched", budget_of(p, nova)["status"] == "active")

    # Every month.
    p.put(f"/v1/budgets/{lyra['id']}", {"cents": 1000, "cadence": "monthly", "mode": M})
    out, _ = buy(l, 800)
    check("A monthly budget is spent like any other", out.get("paid") and balance(l, M)["budget_left_cents"] == 200, out)
    advance(32)
    check("...and is full again the next month, with nothing carried over", balance(l, M)["budget_left_cents"] == 1000, balance(l, M))
    dev("clock", {"reset": True})

    # A limit set on the balance is the default for every Silicon. It never binds the Carbon.
    p.patch("/v1/limits", {"max_payment_cents": 200, "mode": M})
    out, _ = buy(o, 250)
    refused("A limit set for all Silicons applies to a Silicon without its own", out, "over_limit")
    out, _ = buy(p, 300)
    check("...and never to the Carbon's own payments", out.get("paid"), out)
    p.patch("/v1/limits", {"max_payment_cents": None, "mode": M})

    p.post(f"/v1/budgets/{nova['id']}/remove", {"mode": M})
    out, _ = buy(n, 100)
    refused("A removed budget can't spend", out, "no_budget")
    kinds = [h["kind"] for h in p.get(f"/v1/history?mode={M}&limit=200")["items"]]
    check("Budgets given, changed, paused, taken back and removed are all in the history",
        all(k in kinds for k in ("budget_given", "budget_changed", "budget_paused", "budget_taken_back", "budget_removed", "request_answered", "limits_changed")), sorted(set(kinds)))
    total = sum(h["cents"] for h in p.get(f"/v1/history?mode={M}&limit=500")["items"])
    check("The history adds up to the balance, to the cent", total == balance(p, M)["spendable_cents"], (total, balance(p, M)))


# ---------------------------------------------------------------- subscriptions

def go_to(timestamp, days_before=0.0):
    """Moves the clock to a moment (minus some days) and runs what became due."""
    now = dev("clock", {})["now"]
    return advance((timestamp - now) / 86400 - days_before)


def outbox(kind=None):
    items = dev("outbox")["items"]
    return [m for m in items if kind is None or m["type"].endswith(kind)]


@section
def subscriptions():
    M = "test"
    s = seller()
    a = carbon("dara")
    p = Pay(a)
    test_money(p, 5000)
    plan = product(s, "demo-write", "Pro plan", 1000, mode=M, kind="subscription", period="month")
    c = checkout(s, "demo-write", mode=M, product_id=plan["id"], customer=a["uuid"])
    done = p.post(f"/v1/checkouts/{c['id']}/pay")
    sub = done["subscription"]
    check("Subscribing pays the first period and starts the subscription", done["paid"] and sub["status"] == "active" and done["payment"]["kind"] == "subscription" and balance(p, M)["total_cents"] == 4000, done)
    check("The first period ends a month later", 27 * 86400 < sub["period_end"] - sub["period_start"] < 32 * 86400, sub)
    check("The seller sees the subscriber", s.get(f"/v1/apps/demo-write/subscriptions?mode={M}")["items"][0]["id"] == sub["id"])

    go_to(sub["period_end"], 0.5)
    told = [m for m in outbox("renewalTomorrow") if sub["id"] in json.dumps(m)]
    check("A day before the renewal the subscriber is told how much will be taken and from where", told and "Tomorrow $10.00 will be taken" in told[-1]["data"]["summary"], told[-1:] or outbox()[:3])
    go_to(sub["period_end"], -0.1)
    mine = p.get(f"/v1/subscriptions?mode={M}")["items"][0]
    check("The renewal is paid from the balance", mine["status"] == "active" and balance(p, M)["total_cents"] == 3000 and mine["period_start"] == sub["period_end"], mine)
    renewals = [x for x in s.get(f"/v1/apps/demo-write/payments?mode={M}")["items"] if x["kind"] == "renewal" and x["subscription_id"] == sub["id"]]
    check("The renewal is its own payment, with its own fee", len(renewals) == 1 and renewals[0]["fee_cents"] == 25, renewals)

    # Cancel: stays active until the end of the period already paid for, then ends. No refund, no further charge.
    cancelled = p.post(f"/v1/subscriptions/{sub['id']}/cancel")
    check("Cancelling keeps it active until the end of the paid period", cancelled["subscription"]["status"] == "active" and cancelled["subscription"]["cancel_at_period_end"], cancelled)
    go_to(cancelled["subscription"]["period_end"], -0.1)
    mine = p.get(f"/v1/subscriptions?mode={M}")["items"][0]
    check("...then it ends, and nothing more is taken", mine["status"] == "cancelled" and balance(p, M)["total_cents"] == 3000, mine)
    dev("clock", {"reset": True})

    # Not enough balance at renewal: past due, then cancelled after 3 days.
    b = carbon("eli")
    q = Pay(b)
    test_money(q, 1200)
    c = checkout(s, "demo-write", mode=M, product_id=plan["id"], customer=b["uuid"])
    sub = q.post(f"/v1/checkouts/{c['id']}/pay")["subscription"]
    go_to(sub["period_end"], 0.5)
    told = [m for m in outbox("renewalTomorrow") if sub["id"] in json.dumps(m)]
    check("The reminder says how much is missing", told and "short by $8.00" in told[-1]["data"]["summary"], told[-1:])
    go_to(sub["period_end"], -0.1)
    mine = q.get(f"/v1/subscriptions?mode={M}")["items"][0]
    check("A renewal that can't be paid makes the subscription past due, and takes nothing", mine["status"] == "past_due" and balance(q, M)["total_cents"] == 200, mine)
    test_money(q, 1000)
    dev("tick", {})
    mine = q.get(f"/v1/subscriptions?mode={M}")["items"][0]
    check("Adding money while past due renews it", mine["status"] == "active" and balance(q, M)["total_cents"] == 200, mine)
    go_to(mine["period_end"], -0.1)
    check("The next renewal can't be paid either: past due again", q.get(f"/v1/subscriptions?mode={M}")["items"][0]["status"] == "past_due")
    advance(3.1)
    mine = q.get(f"/v1/subscriptions?mode={M}")["items"][0]
    check("Still unpaid 3 days after it was due, it is cancelled", mine["status"] == "cancelled", mine)
    dev("clock", {"reset": True})

    # A Silicon subscribes from its budget; its custodian is told.
    nova = silicon(a, "nova")
    n = Pay(nova)
    p.put(f"/v1/budgets/{nova['id']}", {"cents": 1500, "mode": M})
    c = checkout(s, "demo-write", mode=M, product_id=plan["id"])
    done = n.post(f"/v1/checkouts/{c['id']}/pay")
    sub = done["subscription"]
    check("A Silicon subscribes from its budget", done["paid"] and sub["subscriber_kind"] == "silicon" and sub["via_budget"] and done["budget_left_cents"] == 500, done)
    told = [m for m in outbox("siliconSubscribed") if m["recipient"] in (a["uuid"], a["email"])]
    check("Its custodian is told about the subscription", len(told) >= 1, outbox("siliconSubscribed")[-2:])
    go_to(sub["period_end"], -0.1)
    mine = [x for x in p.get(f"/v1/subscriptions?mode={M}")["items"] if x["id"] == sub["id"]][0]
    check("A Silicon's renewal only ever comes from its budget: with $5.00 left of it, it goes past due even though the balance has plenty",
        mine["status"] == "past_due" and balance(p, M)["total_cents"] == 2000, (mine["status"], balance(p, M)))
    p.put(f"/v1/budgets/{nova['id']}", {"cents": 3000, "mode": M})
    dev("tick", {})
    mine = [x for x in p.get(f"/v1/subscriptions?mode={M}")["items"] if x["id"] == sub["id"]][0]
    check("Giving the Silicon more budget renews it", mine["status"] == "active", mine)
    check("The custodian can cancel a Silicon's subscription", p.post(f"/v1/subscriptions/{sub['id']}/cancel")["subscription"]["cancel_at_period_end"])
    refused("A stranger can't cancel it", q.post(f"/v1/subscriptions/{sub['id']}/cancel", expect=None), "subscription_not_found")
    dev("clock", {"reset": True})

    # The seller cancels at once, and Team of Silicons refunds a subscription.
    c = checkout(s, "demo-write", mode=M, product_id=plan["id"], customer=a["uuid"])
    sub = p.post(f"/v1/checkouts/{c['id']}/pay")["subscription"]
    ended = s.post(f"/v1/apps/demo-write/subscriptions/{sub['id']}/cancel", {"immediately": True, "reason": "Plan retired"})
    check("The seller can end a subscription at once", ended["subscription"]["status"] == "cancelled", ended)
    before = balance(p, M)["total_cents"]
    back = ADMIN.post(f"/v1/admin/subscriptions/{sub['id']}/refund", {"reason": "Charged after the plan was retired"})
    check("An admin refunds the last payment of a subscription, with a reason", balance(p, M)["total_cents"] == before + 1000, back)
    refused("An admin action without a reason is refused", ADMIN.post(f"/v1/admin/subscriptions/{sub['id']}/refund", {}, expect=None), "invalid_input")

    yearly = product(s, "demo-write", "Pro plan, yearly", 10000, mode=M, kind="subscription", period="year")
    test_money(p, 10000)
    c = checkout(s, "demo-write", mode=M, product_id=yearly["id"], customer=a["uuid"])
    sub = p.post(f"/v1/checkouts/{c['id']}/pay")["subscription"]
    check("A yearly subscription renews a year later", 364 * 86400 <= sub["period_end"] - sub["period_start"] <= 366 * 86400, sub)
    refused("Card approvals for renewals aren't offered in test mode, and it says why",
        p.post("/v1/topups", {"checkout_id": checkout(s, "demo-write", mode=M, product_id=plan["id"], customer=a["uuid"])["id"], "autopay": "card", "cents": 1000}, expect=None), "approval_not_available")


@section
def mandates():
    """Real approvals with Razorpay's test recurring card: a subscription's shortfall and a monthly auto top-up."""
    if os.environ.get("PAYMENTS_RAZORPAY_URL"):
        print("  NOTE  The charge on an approved card is answered by scripts/razorpay_standin.py, not by Razorpay; everything else is Razorpay.")
    s = seller()
    a = carbon("farah")
    p = Pay(a)
    plan = product(s, "demo-write", "Team plan", 1000, kind="subscription", period="month")
    c = checkout(s, "demo-write", product_id=plan["id"], customer=a["uuid"])
    refused("An approval needs the phone number the bank knows the buyer by", p.post("/v1/topups", {"checkout_id": c["id"], "country": "IN", "autopay": "card"}, expect=None), "invalid_input")
    top = p.post("/v1/topups", {"checkout_id": c["id"], "country": "IN", "autopay": "card", "contact": "+919999999999"})
    check("Subscribing by card asks Razorpay for an approval of exactly the subscription's price", top["razorpay"]["recurring"] and top["razorpay"]["customer_id"], top["razorpay"])
    def approval(order):
        # Looked up by id: since 2026-12-10 Razorpay's list of a customer's tokens comes back empty in test mode.
        pays = razorpay("GET", f"/orders/{order['order_id']}/payments").get("items", [])
        token = next((x["token_id"] for x in pays if x.get("token_id")), None)
        return razorpay("GET", f"/customers/{order['customer_id']}/tokens/{token}") if token else {}
    ended = lambda answer: "does not exist" in (answer.get("error") or {}).get("description", "")
    done = p.finish(top, method="recurring")
    if not check("The first payment with the approved card starts the subscription", done.get("paid") and done.get("checkout", {}).get("subscription", {}).get("status") == "active", done):
        return
    sub = p.get("/v1/subscriptions")["items"][0]
    check("The approval is kept for this subscription only, for its own price", sub["renews_from_card_or_upi"] and sub["mandate_max_minor"] == top["topup"]["paid_minor"], sub)
    go_to(sub["period_end"], -0.1)
    mine = p.get("/v1/subscriptions")["items"][0]
    tops = [t for t in p.get("/v1/topups")["items"] if t["purpose"] == "renewal"]
    past_due = lambda: [h["summary"] for h in p.get("/v1/history?limit=20")["items"] if h["kind"] == "subscription_past_due"]
    renewals = lambda: [t for t in p.get("/v1/topups")["items"] if t["purpose"] == "renewal"]
    # A live bank takes the money 25 to 36 hours after it is asked. The stand-in accepts the charge and pays nothing, and
    # since 2026-12-25 (or a little before) so does Razorpay's test mode: the payment stays "created" for some minutes.
    waiting = os.environ.get("STANDIN_WAIT") or (mine["status"] == "active" and [t["status"] for t in tops] == ["created"])
    if waiting:
        check("While the bank has not taken the money yet the subscription stays active and nobody is told it failed",
            mine["status"] == "active" and len(tops) == 1 and tops[0]["status"] == "created" and not past_due(), (mine["status"], tops, past_due()))
        advance(1.5)
        mine = p.get("/v1/subscriptions")["items"][0]
        check("A day and a half later it is still waiting, and the card was asked once, not again", mine["status"] == "active" and len(renewals()) == 1 and not past_due(), (mine["status"], renewals()))
        advance(1.6)
        mine = p.get("/v1/subscriptions")["items"][0]
        check("Still not confirmed after 3 days, it is past due and the reason is said, and the card is not asked again",
            mine["status"] == "past_due" and len(renewals()) == 1 and "within 3 days" in (past_due() or [""])[0], (mine["status"], past_due()))
        due = renewals()[0]
        paid = razorpay_pay(due["rzp_order_id"], due["paid_minor"], due["currency"])
        settled = p.post(f"/v1/topups/{due['id']}/check", {}, expect=None) if paid.get("razorpay_payment_id") else paid
        mine = p.get("/v1/subscriptions")["items"][0]
        check("When the bank's money lands after all, the subscription renews with nothing left over",
            settled.get("paid") and mine["status"] == "active" and mine["period_start"] == sub["period_end"] and balance(p)["total_cents"] == 0, (settled, mine))
    elif mine["status"] == "active":
        check("With an empty balance the renewal takes only the missing amount from the approved card", len(tops) == 1 and tops[0]["cents"] == 1000 and tops[0]["status"] == "paid", tops)
    else:
        why = [h["summary"] for h in p.get("/v1/history?limit=20")["items"] if h["kind"] == "subscription_past_due"]
        check("When Razorpay refuses the charge on the approved card, the subscription is past due, nothing is added, and the reason is said",
            mine["status"] == "past_due" and balance(p)["total_cents"] == 0 and why and "could not be charged" in why[0], (mine["status"], why))
        skip("With an empty balance the renewal takes only the missing amount from the approved card", "Razorpay answered: " + (why[0].split("charged: ")[-1] if why else "?"))
        # The charge on the approved card can't be tried, but everything around it can: the order made for the renewal
        # is real, so it is paid here the ordinary way, and settling it has to renew the subscription.
        due = next((t for t in tops if t.get("rzp_order_id")), {})
        paid = razorpay_pay(due["rzp_order_id"], due["paid_minor"], due["currency"]) if due else {}
        settled = p.post(f"/v1/topups/{due['id']}/check", {}, expect=None) if paid.get("razorpay_payment_id") else paid
        mine = p.get("/v1/subscriptions")["items"][0]
        check("The renewal's order at Razorpay is for only the missing amount, and once it is paid the subscription renews with nothing left over",
            due.get("cents") == 1000 and settled.get("paid") and mine["status"] == "active" and mine["period_start"] == sub["period_end"] and balance(p)["total_cents"] == 0, (due, settled, mine))
    made = approval(top["razorpay"])
    p.post(f"/v1/subscriptions/{sub['id']}/cancel")  # so the money added below is not taken by this subscription
    dev("clock", {"reset": True})
    dev("tick", {})
    left = approval(top["razorpay"])
    check("Cancelling the subscription ends its approval at Razorpay too", made.get("id") and ended(left), (made, left))

    set_ = p.put("/v1/auto-topup", {"cents": 2000, "country": "IN"})
    check("Auto top-up waits for one approval", set_["auto_topup"]["status"] == "pending", set_)
    started = p.post("/v1/topups", {"cents": 2000, "country": "IN", "auto_topup": True, "autopay": "card", "contact": "+919999999999"})
    first = p.finish(started, method="recurring")
    auto = p.get("/v1/auto-topup")["auto_topup"]
    check("The first payment approves the auto top-up", first.get("paid") and auto["status"] == "active", (first, auto))
    check("The bank is asked to approve exactly the first payment's amount, not a bigger limit", auto["max_minor"] == first["topup"]["paid_minor"] < 1500000, (auto["max_minor"], first["topup"]["paid_minor"]))
    before = balance(p)["total_cents"]
    go_to(auto["next_at"], 0.5)
    check("A day ahead they are told the amount", any("auto top-up adds $20.00" in m["data"]["summary"] for m in outbox("autoTopupTomorrow")), outbox("autoTopupTomorrow")[:1])
    go_to(auto["next_at"], -0.1)
    if balance(p)["total_cents"] == before + 2000:
        check("A month later the same amount is added on its own", True)
    else:
        failed = [m["data"]["summary"] for m in outbox("topupFailed") if "auto top-up failed" in m["data"]["summary"] and m["recipient"] == a["uuid"]]
        if waiting:
            check("While the bank has not taken the month's money yet, nothing is added and nobody is told it failed", balance(p)["total_cents"] == before and not failed, (balance(p), failed[:1]))
        else:
            check("When the monthly charge is refused nothing is added and they are told why", balance(p)["total_cents"] == before and failed, (balance(p), failed[:1]))
            skip("A month later the same amount is added on its own", "Razorpay answered: " + (failed[0] if failed else "?"))
        due = next((t for t in p.get("/v1/topups")["items"] if t["purpose"] == "auto_topup" and t["status"] == "created" and t.get("rzp_order_id")), {})
        paid = razorpay_pay(due["rzp_order_id"], due["paid_minor"], due["currency"]) if due else {}
        settled = p.post(f"/v1/topups/{due['id']}/check", {}, expect=None) if paid.get("razorpay_payment_id") else paid
        again = p.get("/v1/auto-topup")["auto_topup"]
        check("The month's order at Razorpay is for the same amount, paying it adds exactly that, and the next one is a month later",
            due.get("cents") == 2000 and settled.get("paid") and balance(p)["total_cents"] == before + 2000 and again["next_at"] > auto["next_at"] + 27 * 86400, (due, settled, again))
    dev("clock", {"reset": True})
    smaller = p.put("/v1/auto-topup", {"cents": 1000, "country": "IN"})
    bigger = p.put("/v1/auto-topup", {"cents": 3000, "country": "IN"})
    check("A smaller amount fits the approval; a bigger one has to be approved again, and says the approved amount",
        smaller["auto_topup"]["status"] == "active" and bigger["auto_topup"]["status"] == "pending" and "you approved" in bigger["next"], (smaller, bigger))
    p.put("/v1/auto-topup", {"cents": 2000, "country": "IN"})
    refused("An auto top-up above what Indian banks allow without asking each time is refused", p.put("/v1/auto-topup", {"cents": 50000, "country": "IN"}, expect=None), "over_bank_limit")
    made = approval(started["razorpay"])
    p.delete("/v1/auto-topup")
    check("Auto top-up can be turned off", p.get("/v1/auto-topup")["auto_topup"]["status"] == "off", p.get("/v1/auto-topup"))
    dev("tick", {})
    left = approval(started["razorpay"])
    check("Turning auto top-up off ends its approval at Razorpay too", made.get("id") and ended(left), (made, left))
    refused("Outside India auto top-up isn't offered, and it says why", Pay(carbon("gus")).put("/v1/auto-topup", {"cents": 2000, "country": "US"}, expect=None), "approval_not_available")


# ---------------------------------------------------------------- refunds and fee tiers

@section
def demo():
    """Everyone has a demo shop of their own, where both sides of a payment can be tried with pretend money."""
    M = "test"
    a, other = carbon("demi"), carbon("nosy")
    p, stranger = Pay(a), Pay(other)
    shop = p.get("/v1/apps")["demo_app_id"]
    at = f"/v1/apps/{shop}"
    seller_page = p.get(f"{at}/seller")
    check("A demo shop is there the first time it is opened, and can't take real money", seller_page["branding"]["name"] == "Demo Shop" and not seller_page["can_take_real_money"], seller_page)
    items = {i["name"]: i for i in p.get(f"{at}/products?mode={M}")["items"]}
    check("It has something small, something that renews and something expensive", {i["kind"] for i in items.values()} == {"one_time", "subscription"} and len(items) == 3, items)
    refused("Nobody else can open it", stranger.get(f"{at}/seller", expect=None), "not_your_demo")
    refused("Not even an admin", ADMIN.get(f"{at}/seller", expect=None), "not_your_demo")
    refused("It has no live mode", p.get(f"{at}/payments?mode=live", expect=None), "demo_only")
    for path, body in (("seller/request", {"sells": "x"}), ("seller/agreement", {"accept": True})):
        refused(f"It can't be approved ({path})", p.post(f"{at}/{path}", body, expect=None), "demo_only")
    refused("It takes no bank details", p.put(f"{at}/payout-details", {}, expect=None), "demo_only")
    refused("It takes no webhook address", p.put(f"{at}/webhook", {"url": "https://example.com/x", "mode": M}, expect=None), "demo_only")

    buy = lambda name: p.post(f"{at}/checkouts", {"product_id": items[name]["id"], "mode": M})["checkout"]
    credits = buy("1,000 credits")
    refused("Its checkout is only shown to its owner", stranger.get(f"/v1/checkouts/{credits['id']}", expect=None), "checkout_not_found")
    refused("And can't be paid by anyone else", stranger.post(f"/v1/checkouts/{credits['id']}/pay", {}, expect=None), "checkout_for_someone_else")

    no = p.post("/v1/topups", {"checkout_id": credits["id"], "cents": 1000, "country": "US", "mode": M, "test_card": "declined"})
    check("A test card can be declined: nothing is added, nothing is bought, and it says why",
        no["paid"] is False and no["failure"] == "The card was declined." and no["topup"]["status"] == "failed" and balance(p, M)["total_cents"] == 0 and p.get(f"/v1/checkouts/{credits['id']}")["checkout"]["status"] == "open", no)
    refused("A declined top-up can't be confirmed into money later", p.post(f"/v1/topups/{no['topup']['id']}/confirm", {}, expect=None), "topup_failed")
    check("And still nothing was added", balance(p, M)["total_cents"] == 0, balance(p, M))
    yes = p.post("/v1/topups", {"checkout_id": credits["id"], "cents": 10000, "country": "US", "mode": M})
    check("With a card that works the shop is paid and the rest stays in the balance", yes["checkout"]["paid"] and balance(p, M)["total_cents"] == 9500, yes)
    check("Buyers don't see the seller's fee in their history", "fee_cents" not in json.dumps(p.get(f"/v1/history?mode={M}")), p.get(f"/v1/history?mode={M}")["items"][:1])
    sale = p.get(f"{at}/payments/{yes['checkout']['payment']['id']}")
    check("The shop sees the sale and its fee", sale["payment"]["fee_cents"] == 25 and sale["payment"]["earning_cents"] == 475, sale["breakdown"])
    check("The first $2,000 of sales isn't described as more", any(x["label"] == "Team of Silicons fee, 5% (buyer outside India)" for x in sale["breakdown"]), sale["breakdown"])
    events = p.get(f"{at}/deliveries?mode={M}")["items"]
    check("The event a real app would be sent is kept to look at", [e["type"] for e in events] == ["payment.paid"] and events[0]["status"] == "demo" and events[0]["body"]["data"]["payment"]["checkout_id"] == credits["id"], events)
    back = p.post(f"{at}/payments/{sale['payment']['id']}/refund", {"reason": "Trying a refund"})
    check("The shop can refund it", back["payment"]["status"] == "refunded" and balance(p, M)["total_cents"] == 10000, back)

    club = buy("Pro plan")
    sub = p.post(f"/v1/checkouts/{club['id']}/pay", {})["subscription"]
    renew = lambda **body: p.post(f"{at}/subscriptions/{sub['id']}/renew", body)
    r = renew()
    check("A subscription can be renewed early", r["result"]["status"] == "renewed" and r["subscription"]["period_end"] > sub["period_start"] + 27 * 86400 and balance(p, M)["total_cents"] == 10000 - 2400, r)
    r = renew(fail=True)
    dev("tick", {})
    check("A renewal can be made to fail, and stays past due", p.get(f"/v1/subscriptions?mode={M}")["items"][0]["status"] == "past_due" and r["result"]["status"] == "past_due", r)
    r = renew()
    check("And is active again once it is paid", r["subscription"]["status"] == "active" and balance(p, M)["total_cents"] == 10000 - 3600, r)
    advance(32)
    ended = p.get(f"/v1/subscriptions?mode={M}")["items"][0]
    check("Left alone it ends by itself and takes nothing more", ended["status"] == "cancelled" and balance(p, M)["total_cents"] == 10000 - 3600, ended)
    dev("clock", {"reset": True})

    nova = silicon(a, "nova")
    as_nova = lambda name: p.post(f"/v1/checkouts/{p.post(f'{at}/checkouts', {'product_id': items[name]['id'], 'mode': M, 'customer': nova['id']})['checkout']['id']}/pay", {"as": nova["id"]}, expect=None)
    refused("Paying as a Silicon without a budget is refused like it would be for the Silicon", as_nova("1,000 credits"), "no_budget")
    p.put(f"/v1/budgets/{nova['id']}", {"cents": 2000, "kind": "shared", "approval_above_cents": 1000, "mode": M})
    paid = as_nova("1,000 credits")
    check("With a budget it is paid from it, and the Carbon who pressed the button is on record", paid.get("paid") and paid["budget_left_cents"] == 1500 and paid["payment"]["buyer_id"] == nova["id"] and paid["payment"]["paid_by"] == a["uuid"], paid)
    asked = as_nova("Pro plan")
    check("Above its limit it becomes a request", asked.get("needs_approval") and asked["request"]["silicon"] == nova["uuid"], asked)
    mine = p.post(f"{at}/checkouts", {"product_id": items["1,000 credits"]["id"], "mode": M})["checkout"]
    refused("Someone else's Silicon can't be used", stranger.post(f"/v1/checkouts/{mine['id']}/pay", {"as": nova["id"]}, expect=None), "not_your_silicon")
    other = p.get("/v1/me")["account"]["id"]
    refused("A demo shop can't put a checkout in front of a stranger", p.post(f"{at}/checkouts", {"name": "Overdue fee", "cents": 900, "mode": M, "customer": stranger.get("/v1/me")["account"]["id"]}, expect=None), "not_your_customer")
    check("Its owner can be named as the customer", p.post(f"{at}/checkouts", {"name": "For me", "cents": 900, "mode": M, "customer": other})["checkout"]["customer"] == a["uuid"])
    delivery = p.get(f"{at}/deliveries?mode={M}")["items"][0]
    refused("A demo event can't be sent again: it never had anywhere to go", p.post(f"{at}/deliveries/{delivery['id']}/replay", {}, expect=None), "demo_only")
    check("Demo products are products like any other", all(x["id"].startswith("prod_") for x in items.values()), items)
    s = seller()
    live = checkout(s, "demo-write", name="Real thing", cents=500)
    refused("Paying as a Silicon is refused with real money", p.post(f"/v1/checkouts/{live['id']}/pay", {"as": nova["id"]}, expect=None), "test_mode_only")
    refused("A live subscription can't be renewed early", s.post("/v1/apps/demo-write/subscriptions/sub_none/renew", {}, expect=None), "subscription_not_found")
    told = [m for m in outbox() if m["recipient"] in (a["uuid"], a["email"])]
    check("What happened to pretend money says so, and sends no email", told and all(m["channel"] == "ting" and m["data"]["summary"].startswith("Test mode: ") for m in told), told[:3])
    check("Demo shops stay out of the admin's list of sellers", not any(x["app_id"].startswith("demo:") for x in ADMIN.get("/v1/admin/list/sellers")["items"]))
    check("An author finds their apps without typing an id", isinstance(p.get("/v1/apps")["items"], list))


@section
def refunds():
    M = "test"
    s = seller()
    a = carbon("hana")
    p = Pay(a)
    test_money(p, 10000)

    def sale(cents, who=p):
        c = checkout(s, "demo-write", mode=M, name=f"Item {cents}", cents=cents)
        return who.post(f"/v1/checkouts/{c['id']}/pay")["payment"]

    pay = sale(1000)
    r = s.post(f"/v1/apps/demo-write/payments/{pay['id']}/refund", {"cents": 400, "reason": "Part of it was unused"})
    check("A partial refund returns that amount to the buyer and that share of the fee to the seller", r["refund"]["cents"] == 400 and r["refund"]["fee_cents"] == 10 and balance(p, M)["total_cents"] == 9400, r["refund"])
    refused("Refunding more than is left of the payment is refused", s.post(f"/v1/apps/demo-write/payments/{pay['id']}/refund", {"cents": 700, "reason": "x"}, expect=None), "refund_too_large")
    r = s.post(f"/v1/apps/demo-write/payments/{pay['id']}/refund", {"reason": "The rest"})
    check("A refund with no amount returns everything that is left, and all of the fee is back with the seller",
        r["refund"]["cents"] == 600 and r["payment"]["fee_refunded_cents"] == 25 and r["payment"]["status"] == "refunded" and balance(p, M)["total_cents"] == 10000, r)
    check("The buyer's history says nothing about the seller's fee", "fee_" not in json.dumps(p.get(f"/v1/history?mode={M}")["items"]))
    refused("A fully refunded payment can't be refunded again", s.post(f"/v1/apps/demo-write/payments/{pay['id']}/refund", {"reason": "again"}, expect=None), "nothing_to_refund")
    key = "refund-once"
    pay2 = sale(2000)
    first = s.post(f"/v1/apps/demo-write/payments/{pay2['id']}/refund", {"cents": 500, "reason": "Retry test"}, key=key)
    second = s.post(f"/v1/apps/demo-write/payments/{pay2['id']}/refund", {"cents": 500, "reason": "Retry test"}, key=key)
    check("A refund sent twice with the same key happens once", first["refund"]["id"] == second["refund"]["id"] and balance(p, M)["total_cents"] == 8500, (first["refund"]["id"], second["refund"]["id"]))
    refused("Another seller can't refund this payment", Pay(app="demo-studio").post(f"/v1/apps/demo-studio/payments/{pay2['id']}/refund", {"reason": "x"}, expect=None), "payment_not_found")
    refused("The buyer can't refund their own payment", p.post(f"/v1/apps/demo-write/payments/{pay2['id']}/refund", {"reason": "x"}, expect=None), "not_an_author")

    # A refund of money that was set aside goes back to the Silicon's budget, not the Carbon's spendable balance.
    nova = silicon(a, "nova")
    n = Pay(nova)
    p.put(f"/v1/budgets/{nova['id']}", {"cents": 2000, "kind": "set_aside", "mode": M})
    spendable = balance(p, M)["spendable_cents"]
    pay3 = sale(800, n)
    s.post(f"/v1/apps/demo-write/payments/{pay3['id']}/refund", {"reason": "Not needed"})
    check("A refund of set aside money returns to the Silicon's budget", balance(n, M)["budget_left_cents"] == 2000 and balance(p, M)["spendable_cents"] == spendable, (balance(n, M), balance(p, M)))
    told = [m for m in outbox("paymentRefunded") if m["recipient"] in (nova["uuid"], a["uuid"], a["email"])]
    check("The Silicon and its custodian are told about the refund", len({m["recipient"] for m in told}) >= 2, told[-3:])

    # An admin reverses a payment the seller won't refund.
    pay4 = sale(1500)
    before = s.get(f"/v1/apps/demo-write/earnings?mode={M}")
    rev = ADMIN.post(f"/v1/admin/payments/{pay4['id']}/reverse", {"reason": "Seller did not deliver"})
    after = s.get(f"/v1/apps/demo-write/earnings?mode={M}")
    check("An admin can reverse a payment: the buyer gets it all back and the seller's earnings go down by what they earned",
        (before["pending_cents"] + before["available_cents"]) - (after["pending_cents"] + after["available_cents"]) == 1500 - 38, (before["pending_cents"], after["pending_cents"], rev))
    listed = next(r for r in ADMIN.get("/v1/admin/list/refunds")["items"] if r["payment_id"] == pay4["id"])
    check("The admin's list of refunds names what was bought and who bought it", listed["description"] == "Item 1500" and listed["buyer_id"] == a["id"], listed)
    actions = ADMIN.get("/v1/admin/list/admin-actions")["items"]
    check("Each admin action on a balance says whether it was pretend money", all(x["mode"] in ("live", "test") for x in actions if x["balance_id"]) and actions[0]["mode"] == M, actions[:2])
    check("Admin actions are recorded with who, when and why", actions[0]["admin"] and actions[0]["reason"] == "Seller did not deliver" and actions[0]["actor_label"], actions[0])
    refused("Someone who isn't an admin can't use admin actions", p.post(f"/v1/admin/payments/{pay4['id']}/reverse", {"reason": "x"}, expect=None), "admin_only")


@section
def fee_tiers():
    """The fee goes up by 2% once an app has made $2,000 in sales. Counted per app; refunded sales don't count."""
    M = "test"
    studio = Pay(app="demo-studio")
    a, u = carbon("ivo"), carbon("june")
    p, q = Pay(a), Pay(u)
    test_money(p, 400000)
    top = q.post("/v1/topups", {"cents": 100000, "country": "US", "mode": M})

    def sale(who, cents):
        c = checkout(studio, "demo-studio", mode=M, name="Art pack", cents=cents)
        return studio.get(f"/v1/apps/demo-studio/payments/{who.post(f'/v1/checkouts/{c['id']}/pay')['payment']['id']}?mode={M}")["payment"]

    first = sale(p, 150000)
    check("Below $2,000 in sales: 2.5% for a buyer in India", (first["fee_bps"], first["fee_cents"]) == (250, 3750), first)
    check("Below $2,000 in sales: 5% for a buyer elsewhere", sale(q, 10000)["fee_bps"] == 500)
    crossing = sale(p, 60000)
    check("The sale that crosses $2,000 still pays the starting fee", crossing["fee_bps"] == 250, crossing)
    after_in, after_us = sale(p, 10000), sale(q, 10000)
    check("After $2,000: 4.5% for a buyer in India, 7% elsewhere", (after_in["fee_bps"], after_in["fee_cents"], after_us["fee_bps"], after_us["fee_cents"]) == (450, 450, 700, 700), (after_in, after_us))
    tier = studio.get(f"/v1/apps/demo-studio/seller?mode={M}")["fees"]
    check("The seller sees which fee applies now and how far the next step is", tier["sales_cents"] >= 200000 and tier["india_bps"] == 450 and tier["elsewhere_bps"] == 700 and tier["until_threshold_cents"] == 0, tier)
    # Refund the big first sale: lifetime sales fall back under $2,000, and so does the fee.
    studio.post(f"/v1/apps/demo-studio/payments/{first['id']}/refund", {"reason": "Fee tier test"})
    back = sale(p, 1000)
    check("Refunded sales don't count towards the $2,000", back["fee_bps"] == 250, back)
    write = seller()
    other = checkout(write, "demo-write", mode=M, name="Other app", cents=1000)
    paid = p.post(f"/v1/checkouts/{other['id']}/pay")["payment"]
    check("The $2,000 is counted for each app on its own", write.get(f"/v1/apps/demo-write/payments/{paid['id']}?mode={M}")["payment"]["fee_bps"] == 250)
    odd = sale(p, 333)
    check("Fees are whole cents, rounded to the nearest: 2.5% of $3.33 is 8 cents", odd["fee_cents"] == 8 and odd["earning_cents"] == 325, odd)


# ---------------------------------------------------------------- orgs

@section
def orgs():
    M = "test"
    s = seller()
    studio = Pay(app="demo-studio")
    owner, dev_member, outsider = carbon("olga"), carbon("pim"), carbon("quin")
    bot = silicon(owner, "orgbot")
    org = f"org_{unique()}"
    directory(orgs={org: {"name": "Acme Labs", "members": [member(owner, "owner"), member(dev_member), member(bot)]}})
    o, m, b, x = Pay(owner), Pay(dev_member), Pay(bot), Pay(outsider)
    me = o.get("/v1/me")
    check("An org owner is recognised from Silicon Organizations", me["org"] and me["org"]["admin"] and me["org"]["name"] == "Acme Labs", me)
    test_money(o, 50000)
    view = balance(o, M)
    check("An org has one Silicon Balance for the whole org", view["owner"].get("org_id") == org and view["total_cents"] == 50000, view)
    refused("A member who isn't an owner or admin can't add money to the org", m.post("/v1/topups", {"cents": 1000, "country": "IN", "mode": M}, expect=None), "org_admin_only")
    refused("...or see or change the org's budgets", m.get(f"/v1/budgets?mode={M}", expect=None), "org_admin_only")
    members = o.get("/v1/org/members")["items"]
    check("Owners see every member, Carbons and Silicons", {x_["id"] for x_ in members} == {owner["id"], dev_member["id"], bot["id"]}, members)

    def buy(who, seller_pay, app, cents):
        c = checkout(seller_pay, app, mode=M, name="Seat", cents=cents)
        return who.post(f"/v1/checkouts/{c['id']}/pay", expect=None)

    check("The owner isn't listed as someone waiting for a budget", owner["uuid"] not in [w["holder"] for w in o.get(f"/v1/budgets?mode={M}")["without_budget"]])
    refused("A member with no budget can't spend the org's balance", buy(m, s, "demo-write", 500), "no_budget")
    o.put(f"/v1/budgets/{dev_member['id']}", {"cents": 5000, "cadence": "monthly", "scope": "only", "scope_apps": ["demo-write"], "mode": M})
    o.put(f"/v1/budgets/{bot['id']}", {"cents": 3000, "scope": "except", "scope_apps": ["demo-studio"], "mode": M})
    done = buy(m, s, "demo-write", 1200)
    check("A member spends the org's balance through their budget", done.get("paid") and done["budget_left_cents"] == 3800 and balance(o, M)["total_cents"] == 48800, done)
    seat = checkout(s, "demo-write", mode=M, name="Bought for Pim", cents=100)
    asked = m.post("/v1/requests", {"kind": "payment", "checkout_id": seat["id"]})["request"]
    bought = o.post(f"/v1/requests/{asked['id']}/answer", {"answer": "buy"})["result"]["payment"]
    check("What an org buys for a Carbon is recorded as a Carbon's", bought["buyer"] == dev_member["uuid"] and bought["buyer_kind"] == "carbon", bought)
    s.post(f"/v1/apps/demo-write/payments/{bought['id']}/refund", {"reason": "Only a check"})
    second = carbon("rhea")
    directory(orgs={org: {"name": "Acme Labs", "members": [member(owner, "owner"), member(dev_member), member(bot), member(second, "admin")]}})
    added = next(e["ref"] for e in o.get(f"/v1/history?mode={M}")["items"] if e["kind"] == "topup")
    bill = Pay(second).get(f"/v1/topups/{added}")
    check("Another admin can open the org's invoice, and it is billed to the org", bill["billed_to"] == "Acme Labs" and bill["razorpay"] is None, bill)
    refused("...and a member who isn't one can't", m.get(f"/v1/topups/{added}", expect=None), "topup_not_found")
    refused("A budget for only some apps can't be spent elsewhere", buy(m, studio, "demo-studio", 500), "app_not_allowed")
    refused("A budget for everywhere except some apps can't be spent in those", buy(b, studio, "demo-studio", 500), "app_not_allowed")
    check("...and works everywhere else", buy(b, s, "demo-write", 700).get("paid"))
    refused("An org can't give a budget to someone who isn't a member", o.put(f"/v1/budgets/{outsider['id']}", {"cents": 500, "mode": M}, expect=None), "not_a_member")
    refused("Someone outside the org can't touch its budgets", x.post(f"/v1/budgets/{dev_member['id']}/pause", {"mode": M}, expect=None), "no_budget")
    check("A member sees only their own budget", balance(m, M)["view"] == "budget" and balance(m, M)["budget_left_cents"] == 3800 and "total_cents" not in balance(m, M), balance(m, M))

    spend = o.get(f"/v1/org/spending?mode={M}")
    by_member = {r["label"]: r["cents"] for r in spend["by_member"]}
    by_app = {r["key"]: r["cents"] for r in spend["by_app"]}
    check("Owners see spending by member, by app and by day", by_member == {dev_member["id"]: 1200, bot["id"]: 700} and by_app == {"demo-write": 1900} and spend["by_day"][0]["cents"] == 1900, spend)
    refused("Members don't see everyone's spending", m.get(f"/v1/org/spending?mode={M}", expect=None), "org_admin_only")

    refused("A GSTIN has to look like one", o.put("/v1/org/gstin", {"gstin": "NOTAGSTIN", "mode": M}, expect=None), "invalid_input")
    saved = o.put("/v1/org/gstin", {"gstin": "29ABCDE1234F1Z5", "mode": M})
    check("An org in India can save its GSTIN for its invoices", balance(o)["gstin"] == "29ABCDE1234F1Z5", saved)

    seat = checkout(s, "demo-write", mode=M, name="Seat", cents=100)
    refused("A member who isn't an owner or admin can't pay as another member", m.post(f"/v1/checkouts/{seat['id']}/pay", {"as": bot["id"]}, expect=None), "org_admin_only")

    # Money given to an app to use for the org's members.
    refused("Money can't be given to an app that isn't there", o.post("/v1/org/app-funds", {"app_id": "no-such-app-anywhere", "cents": 100, "mode": M}, expect=None), "app_not_found")
    fund = o.post("/v1/org/app-funds", {"app_id": "demo-write", "cents": 10000, "mode": M})
    view = balance(o, M)
    check("Money given to an app leaves the spendable balance and is shown apart", view["spendable_cents"] == 38100 and view["app_funds"] == [{"app_id": "demo-write", "cents": 10000}], view)
    funds = s.get(f"/v1/apps/demo-write/org-funds?mode={M}")["items"]
    check("The app sees what the org gave it", any(f["org_id"] == org and f["cents"] == 10000 for f in funds), funds)
    charged = s.post(f"/v1/apps/demo-write/org-funds/{org}/charge", {"cents": 2500, "description": "Seats for March", "member": dev_member["id"], "mode": M})
    check("The app charges the org's fund: an ordinary sale with its fee", charged["payment"]["kind"] == "org_fund" and charged["payment"]["fee_cents"] == 63 and charged["fund_left_cents"] == 7500, charged)
    refused("The app can't charge more than the org gave it", s.post(f"/v1/apps/demo-write/org-funds/{org}/charge", {"cents": 9000, "description": "Too much", "mode": M}, expect=None), "not_enough_app_fund")
    refused("Another app can't charge this app's fund", studio.post(f"/v1/apps/demo-studio/org-funds/{org}/charge", {"cents": 100, "description": "Sneaky", "mode": M}, expect=None), "not_enough_app_fund")
    back = o.post("/v1/org/app-funds/demo-write/take-back", {"mode": M})
    check("The org can take back what the app hasn't used", balance(o, M)["spendable_cents"] == 38100 + 7500 and balance(o, M)["app_funds"] == [], back)

    # Leaving the org ends the budget.
    directory(orgs={org: {"name": "Acme Labs", "members": [member(owner, "owner"), member(bot)]}})
    left = buy(m, s, "demo-write", 100)
    check("A member who left the org can't spend its balance any more", code(left) in ("no_budget", "not_enough_balance"), left)
    total = sum(h["cents"] for h in o.get(f"/v1/history?mode={M}&limit=500")["items"])
    check("The org's history adds up to its balance", total == balance(o, M)["spendable_cents"], (total, balance(o, M)))


# ---------------------------------------------------------------- earnings and payouts

@section
def payouts():
    s = seller()
    studio = Pay(app="demo-studio")
    if not studio.get("/v1/apps/demo-studio/seller")["can_take_real_money"]:
        studio.post("/v1/apps/demo-studio/seller/request", {"sells": "Art packs"}, expect=None)
        refused("Before approval a seller can't be paid out", studio.post("/v1/apps/demo-studio/payouts", {}, expect=None), "seller_not_approved")
        ADMIN.post("/v1/admin/sellers/demo-studio/approve", {"reason": "Checked their site"})
        refused("An approved seller still has to accept the seller agreement", studio.post("/v1/apps/demo-studio/checkouts", {"name": "Art", "cents": 500, "mode": "live"}, expect=None), "seller_not_approved")
        studio.post("/v1/apps/demo-studio/seller/agreement", {"accept": True})
    a = carbon("rhea")
    p = Pay(a)
    p.add_money(20000, method="netbanking")

    def sale(seller_pay, app, cents):
        c = checkout(seller_pay, app, name="Bundle", cents=cents)
        return p.post(f"/v1/checkouts/{c['id']}/pay")["payment"]

    base = studio.get("/v1/apps/demo-studio/earnings")
    sale(studio, "demo-studio", 4000)
    e = studio.get("/v1/apps/demo-studio/earnings")
    check("New earnings wait 3 days before they can be paid out", e["pending_cents"] - base["pending_cents"] == 3900 and e["available_cents"] == base["available_cents"], e)
    advance(3.1)
    e = studio.get("/v1/apps/demo-studio/earnings")
    check("After 3 days they are available", e["available_cents"] - base["available_cents"] == 3900 and e["pending_cents"] == base["pending_cents"], e)
    if e["available_cents"] < 5000:
        refused("A payout needs at least $50 available", studio.post("/v1/apps/demo-studio/payouts", {"legal_name": "Studio LLP", "country": "IN", "bank": {"account_number": "000111222333", "ifsc": "HDFC0000001"}, "tax": {"pan": "ABCDE1234F"}}, expect=None), "below_minimum")
    sale(studio, "demo-studio", 8000)
    advance(3.1)
    available = studio.get("/v1/apps/demo-studio/earnings")["available_cents"]
    refused("The first payout asks for the seller's details", studio.post("/v1/apps/demo-studio/payouts", {}, expect=None), "payout_details_needed")
    refused("Sellers in India need a PAN", studio.post("/v1/apps/demo-studio/payouts", {"legal_name": "Studio LLP", "country": "IN", "bank": {"account_number": "000111222333", "ifsc": "HDFC0000001"}}, expect=None), "invalid_input")
    details = {"legal_name": "Studio LLP", "country": "IN", "bank": {"account_number": "000111222333", "ifsc": "HDFC0000001"}, "tax": {"pan": "ABCDE1234F"}}
    quote = studio.get("/v1/apps/demo-studio/payouts/quote?country=IN")
    check("A payout to a bank in India is in rupees and costs nothing", quote["currency"] == "INR" and quote["cost_cents"] == 0 and quote["available_cents"] == available, quote)
    out = studio.post("/v1/apps/demo-studio/payouts", details)["payout"]
    check("Asking for a payout takes everything available, and the details are kept for next time", out["cents"] == available and out["status"] == "requested" and studio.get("/v1/apps/demo-studio/earnings")["available_cents"] == 0, out)
    shown = studio.get("/v1/apps/demo-studio/payout-details")["details"]
    check("Bank details are never shown back in full", shown["bank"]["account_number"] == "••••2333" and shown["tax"]["pan"] == "••••234F", shown)
    refused("With nothing left available a second payout is refused", studio.post("/v1/apps/demo-studio/payouts", {}, expect=None), "below_minimum")
    listed = ADMIN.get("/v1/admin/list/payouts")["items"][0]
    check("Admins see the payout with the bank details they need to pay it by hand", listed["id"] == out["id"] and listed["details"]["bank"]["account_number"] == "000111222333", listed)
    refused("Marking a payout paid needs the bank reference", ADMIN.post(f"/v1/admin/payouts/{out['id']}/pay", {"reason": "Paid"}, expect=None), "invalid_input")
    ADMIN.post(f"/v1/admin/payouts/{out['id']}/decline", {"reason": "Name on the account does not match"})
    e = studio.get("/v1/apps/demo-studio/earnings")
    check("A declined payout returns to available earnings, with the reason", e["available_cents"] == available and studio.get("/v1/apps/demo-studio/payouts")["items"][0]["reason"] == "Name on the account does not match", e)
    studio.put("/v1/apps/demo-studio/payout-details", {**details, "bank": {"account_number": "999888777666", "ifsc": "ICIC0000002"}})
    refused("Changing bank details holds payouts for 48 hours", studio.post("/v1/apps/demo-studio/payouts", {}, expect=None), "payouts_held")
    advance(2.1)
    out = studio.post("/v1/apps/demo-studio/payouts", {})["payout"]
    ADMIN.post(f"/v1/admin/payouts/{out['id']}/approve", {"reason": "Details checked"})
    paid = ADMIN.post(f"/v1/admin/payouts/{out['id']}/pay", {"reason": "Sent by NEFT", "bank_reference": "NEFT123456"})
    e = studio.get("/v1/apps/demo-studio/earnings")
    check("A paid payout is recorded with its bank reference", paid["status"] == "paid" and e["paid_out_cents"] >= available and e["available_cents"] == 0, (paid, e))
    refused("A paid payout can't be declined afterwards", ADMIN.post(f"/v1/admin/payouts/{out['id']}/decline", {"reason": "Oops"}, expect=None), "wrong_status")

    # A refund after the money was paid out: the seller's earnings go negative and the next sales fill the hole.
    late = sale(studio, "demo-studio", 3000)
    advance(3.1)
    out2 = None
    refused("Under $50 available, no payout", studio.post("/v1/apps/demo-studio/payouts", {}, expect=None), "below_minimum")
    old = [x for x in studio.get("/v1/apps/demo-studio/payments")["items"] if x["cents"] == 8000][0]
    studio.post(f"/v1/apps/demo-studio/payments/{old['id']}/refund", {"reason": "Customer asked after the payout"})
    e = studio.get("/v1/apps/demo-studio/earnings")
    check("A refund after the payout makes the seller's earnings negative: they owe it from future sales", e["available_cents"] + e["pending_cents"] == 2925 - 7800, e)
    check("...and the buyer has their money back at once", balance(p)["total_cents"] == 20000 - 4000 - 3000, balance(p))

    # A seller outside India: wire in dollars, with the bank fee and the CA certificate shown before they confirm.
    ADMIN.post("/v1/admin/sellers/demo-write/freeze-payouts", {"reason": "Checking a dispute"})
    for _ in range(2):
        sale(s, "demo-write", 4000)
    advance(3.1)
    us = {"legal_name": "Write Inc", "country": "US", "bank": {"account_number": "9988776655", "swift": "CHASUS33"}, "tax": {"tax_id": "12-3456789"}}
    refused("Frozen payouts can't be asked for", s.post("/v1/apps/demo-write/payouts", {**us, "confirm_cost_cents": 4000}, expect=None), "payouts_frozen")
    ADMIN.post("/v1/admin/sellers/demo-write/unfreeze-payouts", {"reason": "Dispute closed"})
    quote = s.get("/v1/apps/demo-write/payouts/quote?country=US")
    check("A payout outside India is a wire in dollars that costs $25 bank fee + $15 CA certificate", quote["currency"] == "USD" and quote["cost_cents"] == 4000 and quote["you_receive_minor"] == quote["available_cents"] - 4000, quote)
    need = s.post("/v1/apps/demo-write/payouts", us, expect=None)
    refused("The author has to confirm the cost before it is sent", need, "confirm_cost")
    out = s.post("/v1/apps/demo-write/payouts", {**us, "confirm_cost_cents": 4000})["payout"]
    check("...and then it is requested, with the cost taken out of it", out["cost_cents"] == 4000 and out["paid_minor"] == out["cents"] - 4000 and out["currency"] == "USD", out)
    ADMIN.post(f"/v1/admin/payouts/{out['id']}/pay", {"reason": "Wired", "bank_reference": "SWIFT-778899"})

    left_open = checkout(studio, "demo-studio", name="Art", cents=500)
    ADMIN.post("/v1/admin/sellers/demo-studio/pause", {"reason": "Complaints being looked at"})
    c = studio.post("/v1/apps/demo-studio/checkouts", {"name": "Art", "cents": 500, "mode": "live"}, expect=None)
    refused("A paused seller can't take new payments", c, "seller_paused")
    refused("...and nobody can add money at a checkout it left open", p.post("/v1/topups", {"checkout_id": left_open["id"], "country": "IN"}, expect=None), "seller_paused")
    check("...but still sees its earnings and can refund", "available_cents" in studio.get("/v1/apps/demo-studio/earnings"))
    ADMIN.post("/v1/admin/sellers/demo-studio/resume", {"reason": "Resolved"})


# ---------------------------------------------------------------- admin

@section
def admin_powers():
    s = seller()
    a = carbon("sana")
    p = Pay(a)
    r1 = p.add_money(1500)
    r2 = p.add_money(2500, method="netbanking")
    c = checkout(s, "demo-write", name="Small thing", cents=600)
    p.post(f"/v1/checkouts/{c['id']}/pay")
    bal = balance(p)
    over = ADMIN.get("/v1/admin/overview")
    check("Admins see an overview of everything", over["totals"]["balances_cents"] >= 3400 and "sellers_waiting" in over["totals"] and over["feed"], over["totals"])
    pretend = {b["id"] for b in ADMIN.get("/v1/admin/list/balances?limit=500")["items"] if b["mode"] == "test"}
    check("...of real money only", not any(e["balance_id"] in pretend for e in over["feed"]), over["feed"][:2])
    found = [x for x in ADMIN.get("/v1/admin/list/balances?limit=500")["items"] if x["id"] == bal["balance_id"]]
    check("Admins can find any balance", found and found[0]["cents"] == 3400, found)

    ADMIN.post(f"/v1/admin/balances/{bal['balance_id']}/freeze", {"reason": "Card owner reported fraud"})
    c2 = checkout(s, "demo-write", name="While frozen", cents=300)
    refused("A frozen balance can't pay", p.post(f"/v1/checkouts/{c2['id']}/pay", expect=None), "balance_frozen")
    refused("...and can't add money", p.post("/v1/topups", {"cents": 1000, "country": "IN"}, expect=None), "balance_frozen")
    ADMIN.post(f"/v1/admin/balances/{bal['balance_id']}/unfreeze", {"reason": "Cleared"})

    nova = silicon(a, "nova")
    p.put(f"/v1/budgets/{nova['id']}", {"cents": 1000})
    bid = p.get("/v1/budgets")["items"][0]["id"]
    ADMIN.post(f"/v1/admin/budgets/{bid}/freeze", {"reason": "Silicon misbehaving"})
    refused("A budget frozen by an admin can't spend", Pay(nova).post(f"/v1/checkouts/{c2['id']}/pay", expect=None), "budget_frozen")
    ADMIN.post(f"/v1/admin/budgets/{bid}/unfreeze", {"reason": "Fixed"})

    # Unused balance goes back to where it came from, through Razorpay.
    refused("More than the unused balance can't be sent back", ADMIN.post(f"/v1/admin/balances/{bal['balance_id']}/refund-unused", {"cents": 99999, "reason": "x"}, expect=None), "invalid_input")
    back = ADMIN.post(f"/v1/admin/balances/{bal['balance_id']}/refund-unused", {"cents": 3000, "reason": "Closing the account"})
    check("An admin sends unused balance back to the payment methods it came from, newest first", sum(x["cents"] for x in back["sent"]) == 3000 and back["not_sent_cents"] == 0 and balance(p)["total_cents"] == 400 and len(back["sent"]) == 2, back)
    at_rzp = [razorpay("GET", f"/payments/{t['topup']['rzp_payment_id']}") for t in (r1, r2)]
    check("Razorpay shows those refunds on the original payments", sum(x["amount_refunded"] for x in at_rzp) > 0 and at_rzp[1]["amount_refunded"] == r2["topup"]["paid_minor"], [(x["amount"], x["amount_refunded"]) for x in at_rzp])
    kinds = [h["kind"] for h in p.get("/v1/history")["items"]]
    check("The buyer's history shows it", "balance_refunded" in kinds, kinds)
    # Razorpay takes a refund back in the same rupees the payment brought in, so the exchange loss goes with it.
    us_loss = lambda: sum(x["fx_loss_cents"] or 0 for x in ADMIN.get("/v1/admin/economics")["money_in"] if x["country"] == "US")
    before = us_loss()
    u = Pay(carbon("uma"))
    u.add_money(2500, country="US", method="visa_intl")
    lost = us_loss()
    ADMIN.post(f"/v1/admin/balances/{u.get('/v1/balance')['balance_id']}/refund-unused", {"reason": "Changed their mind"})
    check("Money paid in dollars and sent back no longer counts as an exchange loss", lost > before and us_loss() == before, (before, lost, us_loss()))

    day = time.strftime("%Y-%m-%d", time.gmtime())
    rec = ADMIN.post("/v1/admin/reconcile", {"day": day, "reason": "Daily check"})
    books = rec["report"]["books"]
    # Payments made minutes ago may not be in Razorpay's list yet; each of ours that is missing there is looked up on its own.
    # "no top-up for" are payments from earlier runs of this script, made before the database was emptied.
    check("Our records match Razorpay's for today", rec["report"]["our_topups_that_day"] >= 2 and not [x for x in rec["report"]["problems"] if "no top-up for" not in x["problem"]], rec["report"])
    check("Everything added = still held + spent + sent back", books["added"] - books["sent_back"] == books["balances"] + books["set_aside"] + books["app_funds"] + books["spent"] and books["balances_off_from_history"] == 0, books)
    for what in ("topups", "payments", "subscriptions", "refunds", "requests", "payouts", "sellers", "budgets", "history", "reconciliations"):
        ADMIN.get(f"/v1/admin/list/{what}")
    check("Admins can list everything", True)
    eco = ADMIN.get("/v1/admin/economics")
    check("Admins see what money in costs and what the fee keeps", eco["totals"]["credited_cents"] > 0 and "margin_cents" in eco and eco["money_in"], eco["totals"])


def razorpay_says(event):
    """Razorpay's own message to us, signed the way it signs."""
    raw = json.dumps(event).encode()
    sig = hmac.new(RUNTIME["razorpay_webhook_secret"].encode(), raw, hashlib.sha256).hexdigest()
    request = urllib.request.Request(f"{API}/v1/razorpay/webhook", data=raw, method="POST", headers={"x-razorpay-signature": sig, "content-type": "application/json"})
    with urllib.request.urlopen(request) as response:
        return response.status


@section
def real_cards():
    """What only happens with real cards: a dispute, a refund made in Razorpay's dashboard, a seller's retry after its proof ran out."""
    p = Pay(carbon("dina"))
    top = p.add_money(1500)["topup"]
    started = p.post("/v1/topups", {"cents": 500, "country": "US"})
    check("Starting a top-up from another country changes nothing until it is paid", balance(p)["country"] == "IN", balance(p)["country"])
    nothing = p.post(f"/v1/topups/{started['topup']['id']}/check")
    check("A window closed without paying is not called pending", nothing["paid"] is False and nothing["pending"] is False, nothing)

    s = seller()
    first = s.post("/v1/apps/demo-write/checkouts", {"name": "Retried", "cents": 700}, key="retry-after-proof")
    fresh = seller()
    again = fresh.post("/v1/apps/demo-write/checkouts", {"name": "Retried", "cents": 700}, key="retry-after-proof")
    check("A seller's retry with a freshly issued proof is recognised", s.auth != fresh.auth and fresh.replayed and again == first, (first, again))
    for made_up in ({"authorization": "app:demo-write"}, {"authorization": "Bearer app:demo-write"}, {"cookie": "sp_session=app:demo-write"}):
        got = http("POST", f"{API}/v1/apps/demo-write/checkouts", {"name": "Retried", "cents": 700}, {"idempotency-key": "retry-after-proof", **made_up})
        check("...and nobody else can read that answer", got[0] in (401, 403) and "checkout" not in got[1], got[:2])

    rec = lambda: ADMIN.post("/v1/admin/reconcile", {"day": time.strftime("%Y-%m-%d", time.gmtime()), "reason": "Daily check"})["report"]["problems"]
    mine = lambda: [x["problem"] for x in rec() if x.get("payment_id") == top["rzp_payment_id"]]
    check("The daily check has nothing to say about an ordinary payment", mine() == [], mine())
    razorpay("POST", f"/payments/{top['rzp_payment_id']}/refund", {"amount": 10000})
    for _ in range(10):
        said = mine()
        if said:
            break
        time.sleep(2)
    check("A refund made in Razorpay's dashboard is found by the daily check", said == ["Razorpay and we don't show the same amount sent back"], said)

    status = razorpay_says({"event": "payment.dispute.created", "payload": {"payment": {"entity": {"id": top["rzp_payment_id"], "order_id": top["rzp_order_id"]}}}})
    c = checkout(s, "demo-write", name="After the dispute", cents=300)
    refused("Once a payment is disputed at the bank its balance can't be spent", p.post(f"/v1/checkouts/{c['id']}/pay", expect=None), "balance_frozen")
    check("...and the history says why", status == 200 and "disputed" in p.get("/v1/history")["items"][0]["summary"], p.get("/v1/history")["items"][0])


@section
def lost_answers():
    """Razorpay does something and its answer never arrives, or two of its answers cross. Test mode never does this, so the stand-in does."""
    standin = os.environ.get("PAYMENTS_RAZORPAY_URL")
    if not standin:
        return skip("Lost and crossed answers from Razorpay", "needs scripts/razorpay_standin.py, see its first lines")
    def fault(method, path, **what):
        assert http("POST", standin.removesuffix("/v1") + "/fault", {"method": method, "path": path, **what})[0] == 200
    p = Pay(carbon("lena"))

    top = p.post("/v1/topups", {"cents": 1000, "country": "IN"})
    order = top["razorpay"]
    paid = razorpay_pay(order["order_id"], order["amount"], "INR")
    fault("GET", f"/payments/{paid['razorpay_payment_id']}", body={"status": "authorized"})
    done = p.post(f"/v1/topups/{top['topup']['id']}/confirm", {"razorpay_payment_id": paid["razorpay_payment_id"], "razorpay_signature": paid["razorpay_signature"]}, expect=None)
    check("A payment Razorpay captured a moment before we did is added, not called an error", done.get("paid") and balance(p)["total_cents"] == 1000, done)

    late = p.post("/v1/topups", {"cents": 400, "country": "IN"})
    items = [{"id": "pay_two", "status": "failed", "error_description": "No."}, {"id": "pay_one", "status": "created"}]
    for these in (items, items[::-1]):
        fault("GET", f"/orders/{late['razorpay']['order_id']}/payments", body={"items": these})
        said = p.post(f"/v1/topups/{late['topup']['id']}/check")
        check("A UPI payment still on its way is pending, also when another try failed", said["paid"] is False and said.get("pending") is True and said["topup"]["status"] == "created", said)

    bid, payment = balance(p)["balance_id"], done["topup"]["rzp_payment_id"]
    back = lambda: razorpay("GET", f"/payments/{payment}")["amount_refunded"]
    fault("POST", f"/payments/{payment}/refund", refuse=400)
    refused("A refund Razorpay refuses is said to be refused", ADMIN.post(f"/v1/admin/balances/{bid}/refund-unused", {"cents": 300, "reason": "Refused"}, expect=None), "gateway_refused")
    check("...and is back in the balance", balance(p)["total_cents"] == 1000 and back() == 0, balance(p))
    fault("POST", f"/payments/{payment}/refund", status=504)
    sent = ADMIN.post(f"/v1/admin/balances/{bid}/refund-unused", {"cents": 300, "reason": "Answer lost"}, expect=None)
    check("A refund that was made but whose answer was lost is counted once, not also put back", sent.get("sent") and balance(p)["total_cents"] == 700 and back() > 0, (sent, balance(p)))
    once = back()
    fault("POST", f"/payments/{payment}/refund", refuse=504)
    ADMIN.post(f"/v1/admin/balances/{bid}/refund-unused", {"cents": 200, "reason": "Never made"}, expect=None)
    check("A refund that was never made is put back", balance(p)["total_cents"] == 700 and back() == once, balance(p))
    refused("An amount that is not a whole number of cents never means everything", ADMIN.post(f"/v1/admin/balances/{bid}/refund-unused", {"cents": "200", "reason": "Typo"}, expect=None), "invalid_input")

    p.put("/v1/auto-topup", {"cents": 2000, "country": "IN"})
    p.finish(p.post("/v1/topups", {"cents": 2000, "country": "IN", "auto_topup": True, "autopay": "card", "contact": "+919999999999"}), method="recurring")
    auto = lambda: p.get("/v1/auto-topup")["auto_topup"]
    asked = lambda: [t for t in p.get("/v1/topups")["items"] if t["purpose"] == "auto_topup"]
    told = lambda: [m for m in outbox("topupFailed") if m["recipient"] == p.account["uuid"] and "auto top-up" in m["data"]["summary"]]
    if not check("Auto top-up is on", auto()["status"] == "active", auto()):
        return
    ADMIN.post(f"/v1/admin/balances/{bid}/freeze", {"reason": "Looking into it"})
    due = auto()["next_at"]
    go_to(due, -0.1)
    check("A frozen balance is not topped up, and the month is skipped", len(asked()) == 1 and auto()["next_at"] > due, (asked(), auto()))
    ADMIN.post(f"/v1/admin/balances/{bid}/unfreeze", {"reason": "Cleared"})
    before = balance(p)["total_cents"]
    fault("POST", "/payments/create/recurring", status=504)
    go_to(auto()["next_at"], -0.1)
    check("A monthly charge whose answer was lost is not called failed", len(asked()) == 2 and not told() and not auto()["last_error"], (asked(), told()[:1], auto()))
    new = next(t for t in asked() if t["status"] == "created")
    p.post(f"/v1/topups/{new['id']}/check")
    check("...and its money is added once Razorpay confirms it", balance(p)["total_cents"] == before + 2000, balance(p))
    p.delete("/v1/auto-topup")


# ---------------------------------------------------------------- webhooks to sellers

RECEIVED = []


class Receiver(BaseHTTPRequestHandler):
    fail = 0

    def log_message(self, *args):
        pass

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("content-length", 0)))
        RECEIVED.append({"headers": {k.lower(): v for k, v in self.headers.items()}, "body": body.decode()})
        status = 500 if Receiver.fail > 0 else 200
        Receiver.fail -= 1
        self.send_response(status)
        self.end_headers()


@section
def webhooks():
    M = "test"
    s = seller()
    server = ThreadingHTTPServer(("127.0.0.1", 8862), Receiver)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        made = s.put("/v1/apps/demo-write/webhook", {"url": "http://localhost:8862/hooks", "mode": M, "rotate": True})
        secret = made["secret"]
        check("The webhook secret is shown once", secret.startswith("whsec_") and s.put("/v1/apps/demo-write/webhook", {"url": "http://localhost:8862/hooks", "mode": M})["secret"] is None, made)
        a = carbon("tess")
        p = Pay(a)
        test_money(p, 5000)
        RECEIVED.clear()
        c = checkout(s, "demo-write", mode=M, name="Hooked", cents=900, metadata={"order": "A-17"})
        pay = p.post(f"/v1/checkouts/{c['id']}/pay")["payment"]
        dev("tick", {})
        got = [r for r in RECEIVED if json.loads(r["body"])["type"] == "payment.paid"]
        if check("payment.paid reaches the seller", len(got) == 1, RECEIVED):
            h, body = got[0]["headers"], got[0]["body"]
            expected = "v1=" + hmac.new(secret.encode(), f"{h['x-payments-timestamp']}.{body}".encode(), hashlib.sha256).hexdigest()
            check("It is signed the Silicon Accounts way: v1=HMAC-SHA256(secret, timestamp.body)", h["x-payments-signature"] == expected, h)
            event = json.loads(body)
            check("It carries the payment and the seller's own metadata", event["data"]["payment"]["id"] == pay["id"] and event["data"]["payment"]["metadata"] == {"order": "A-17"} and event["mode"] == M, event)
        Receiver.fail = 1
        RECEIVED.clear()
        s.post(f"/v1/apps/demo-write/payments/{pay['id']}/refund", {"reason": "Webhook test"})
        dev("tick", {})
        deliveries = s.get(f"/v1/apps/demo-write/deliveries?mode={M}")["items"]
        check("A delivery the seller's server fails stays pending to be retried", deliveries[0]["type"] == "payment.refunded" and deliveries[0]["status"] == "pending" and deliveries[0]["attempts"] == 1, deliveries[0])
        advance(0.01)
        deliveries = s.get(f"/v1/apps/demo-write/deliveries?mode={M}")["items"]
        check("...and is delivered on the retry", deliveries[0]["status"] == "delivered" and deliveries[0]["attempts"] == 2 and len(RECEIVED) == 2, deliveries[0])
        ids = {json.loads(r["body"])["event_id"] for r in RECEIVED}
        check("A retry carries the same event id, so the seller can ignore repeats", len(ids) == 1, ids)
        RECEIVED.clear()
        s.post(f"/v1/apps/demo-write/deliveries/{deliveries[0]['id']}/replay")
        s.post(f"/v1/apps/demo-write/webhook/test?mode={M}")
        dev("tick", {})
        types = sorted(json.loads(r["body"])["type"] for r in RECEIVED)
        check("A delivery can be replayed, and a test ping sent", types == ["payment.refunded", "ping"], types)
        refused("A webhook URL has to be a web address", s.put("/v1/apps/demo-write/webhook", {"url": "ftp://example.com/x", "mode": M}, expect=None), "invalid_input")
        s.delete(f"/v1/apps/demo-write/webhook?mode={M}")
        check("A webhook can be removed", s.get(f"/v1/apps/demo-write/webhook?mode={M}")["webhook"] is None)
    finally:
        server.shutdown()
        dev("clock", {"reset": True})


def main():
    global ADMIN
    ADMIN = Pay(admin())
    wanted = sys.argv[1:] or list(SECTIONS)
    for name in wanted:
        NOW["section"] = name
        print(f"\n== {name}")
        try:
            SECTIONS[name]()
        except Exception as e:  # one broken section must not hide the others
            check(f"{name} ran to the end", False, repr(e))
        finally:
            dev("clock", {"reset": True})
    failed = [r for r in RESULTS if not r["ok"]]
    skipped = [r for r in RESULTS if r.get("skipped")]
    (ROOT / ".dev/acceptance.json").write_text(json.dumps(RESULTS, indent=1))
    print(f"\n{len(RESULTS) - len(failed) - len(skipped)} passed, {len(failed)} failed, {len(skipped)} could not be tried")
    for r in failed:
        print(f"  FAIL [{r['section']}] {r['name']}: {r['detail']}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
