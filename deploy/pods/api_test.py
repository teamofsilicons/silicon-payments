"""The checks of api-test.sh. The list of routes is read from the code, so a route without a test fails this.

For each route: without sign-in, with somebody else's sign-in, with wrong input (all of these must change nothing), then
the normal case. For each change also: no Idempotency-Key, the same key twice, and the same key with another body."""
import collections
import concurrent.futures
import glob
import hashlib
import hmac
import itertools
import json
import re
import subprocess
import time
import urllib.parse
import uuid

from pods import HERE, NAME, Server, StandIn, User, at_once, check, check_logs, confirm, docker, finish, inside, razorpay_says, rows, signed, sql, without_database

HUGE = 10**18
LONG = "x" * 200_000
ROUTES, READS = set(), set()  # READS: the ones that may use what is remembered about a sign-in
for source in glob.glob(f"{HERE}/../../crates/server/src/**/*.rs", recursive=True):
    if source.endswith("_tests.rs"):  # only tests: their routes belong to a stand-in, not to the server
        continue
    for path, methods in re.findall(r'\.route\("([^"]+)",\s*(.+)\)\s*$', open(source, encoding="utf-8").read(), re.M):
        named = re.findall(r"\b(get|read|post|put|patch|delete)\(", methods)
        READS |= {f"GET {path}" for m in named if m == "read"}
        ROUTES |= {f"{m.upper().replace('READ', 'GET')} {path}" for m in named}
TESTED, EVERY = set(), collections.Counter()

one, two, standin = Server("copy-1"), Server("copy-2"), StandIn()
assert one.ready() and two.ready() and standin.ready(path="/control/counts")
turn = itertools.cycle((one, two))
problems = []


def call(method, path, body=None, who=None, **kw):
    """The next copy takes it, so every flow goes through both. An answer of 500 or more is always a failure."""
    credential = {"proof": who.removeprefix("proof:")} if isinstance(who, str) else {"token": who.token} if who else {}
    answer = next(turn).call(method, path, body, **credential, **kw)
    EVERY[answer.status] += 1
    if answer.status >= 500:
        problems.append(f"{method} {path[:80]} {str(body)[:120]} answered {answer}")
    return answer


# Everything a refused call could have changed. Sign-ins, answers to keys and what is only remembered about people are left out.
STATE = "SELECT " + "||'|'||".join(
    f"(SELECT count(*)||':'||COALESCE(md5(string_agg(x::text,'' ORDER BY x::text)),'') FROM {table} x)"
    for table in ("(SELECT id,cents,country,gstin,frozen,max_payment_cents,approval_above_cents,allow_passing FROM balances WHERE cents<>0 OR frozen OR gstin IS NOT NULL OR max_payment_cents IS NOT NULL)",
                  "topups", "auto_topups", "budgets", "app_funds", "(SELECT * FROM sellers WHERE app_id NOT LIKE 'demo:%')", "(SELECT * FROM products WHERE app_id NOT LIKE 'demo:%')", "checkouts", "subscriptions", "payments", "refunds",
                  "requests", "earnings", "payouts", "webhooks", "(SELECT id FROM deliveries)", "(SELECT id FROM outbox)", "history", "rzp_revocations", "reconciliations"))


def test(route, path, body=None, who=None, ok=(200,), strangers=(), wrong=(), anonymous=401, hidden=(), good=None, repeat=True, headers=None, reads_body=True):
    """strangers: (who, the codes they may get). None instead of codes: they get their own, without anything in `hidden`.
    wrong: (what is wrong, body, codes) or (what, body, codes, path). reads_body=False: the body doesn't matter, so a broken one is no mistake."""
    method = route.split()[0]
    TESTED.add(route)
    mine = []

    def expect(what, answer, codes):
        if not (400 <= answer.status < 500 and (answer.code in codes if isinstance(codes, (set, tuple, list)) else answer.status == codes)):
            mine.append(f"{what}: expected {codes}, got {answer}")

    before = sql(STATE)
    asked = 0
    if anonymous:
        expect("without sign-in", call(method, path, body), anonymous)
        asked += 1
        made_up = next(turn).call(method, path, body, token="made-up")
        if route == "POST /v1/auth/logout":  # nothing to end, so it has ended
            if (made_up.status, made_up.body) != (200, {"signed_out": True}):
                mine.append(f"with a made-up sign-in: {made_up}")
        else:
            expect("with a made-up sign-in", made_up, anonymous)
            asked += 1
    for other, codes in strangers:
        answer = call(method, path, body, other)
        asked += 1
        name = other if isinstance(other, str) else other.name
        if codes is None:
            if answer.status != 200 or any(h in answer.raw for h in hidden):
                mine.append(f"{name} sees what isn't theirs: {answer}")
        else:
            expect(f"as {name}", answer, codes)
    for what, bad, codes, *other_path in wrong:
        expect(what, call(method, other_path[0] if other_path else path, bad, who, headers=headers), codes)
        asked += 1
    changes = method != "GET" and not path.startswith(("/v1/auth/", "/v1/dev/", "/v1/razorpay/"))
    if method in ("POST", "PUT", "PATCH") and body is not None and reads_body:
        answer = call(method, path, None, who, raw=b'{"cents": 5, "reason"', headers=headers)
        if not 400 <= answer.status < 500:
            mine.append(f"broken JSON: {answer}")
        asked += 1
    if changes:
        expect("without an Idempotency-Key", call(method, path, body, who, key="", headers=headers), {"idempotency_key_required"})
        asked += 1
    if sql(STATE) != before:
        mine.append("a refused call changed something")
    key = str(uuid.uuid4())
    answer = call(method, path, body, who, headers=headers, **({"key": key} if changes else {}))
    if answer.status not in ok or (good and not good(answer)):
        mine.append(f"the normal case: {answer}")
    if changes and repeat:
        after = sql(STATE)
        again = call(method, path, body, who, key=key, headers=headers)
        if (again.status, again.body, again.headers["idempotent-replayed"]) != (answer.status, answer.body, "true"):
            mine.append(f"the same key again: {again}")
        expect("the same key with another body", call(method, path, {**(body or {}), "another": 1}, who, key=key, headers=headers), {"idempotency_key_reused"})
        if sql(STATE) != after:
            mine.append("the same key a second time changed something")
    check(f"{route}", not mine, "; ".join(mine)[:1500] if mine else f"normal, {asked} refused" + (", same key twice" if changes and repeat else ""))
    return answer


def paid_in(user, cents, **more):
    """Adds real money, as the browser and Razorpay do."""
    started = call("POST", "/v1/topups", {"cents": cents, "country": "IN", **more}, user)
    assert started.status == 200, started
    payment = standin.pay(started.body["razorpay"]["order_id"], "captured")
    done = confirm(next(turn), user, started.body["topup"]["id"], payment)
    assert done.body["paid"] is True, done
    return started.body["topup"]["id"], payment


# ------------------------------------------------------------------ who there is
standin.set(orgs={"olga": {"org_id": "org_acme", "name": "Acme", "admin": True}, "milo": {"org_id": "org_acme", "name": "Acme", "admin": False},
                  "uma": {"org_id": "org_umbrella", "name": "Umbrella", "admin": True}}, authors={"shop": ["arun"], "rival": ["rita"]})
asha, nova, rex, bela, kit, olga, milo, uma, arun, admin = (next(turn).sign_in(n) for n in ("asha", "si.nova", "si.rex", "bela", "si.kit.bela", "olga", "milo", "uma", "arun", "admin"))
SHOP, RIVAL = "proof:shop", "proof:rival"
assert paid_in(bela, 5000) and paid_in(uma, 5000)
not_manager = [(nova, {"carbon_only"}), (milo, {"org_admin_only"})]
not_seller = [(RIVAL, {"wrong_app"}), (asha, {"not_an_author"}), (nova, {"not_an_author"}), (olga, {"not_an_author"}), ("proof:unknown", {"invalid_proof"})]

print("\n--- Open to everyone")
test("GET /healthz", "/healthz", anonymous=None, good=lambda a: a.body["ready"] is True)
test("GET /health", "/health", anonymous=None, good=lambda a: set(a.body) == {"ready", "service", "version"})
test("GET /readyz", "/readyz", anonymous=None, good=lambda a: a.body["ready"] is True)
test("GET /v1/meta", "/v1/meta", anonymous=None, good=lambda a: a.body["accounts_url"] == "https://accounts.example" and a.body["backend_url"] == "https://backend.payments.example.test")
unknown = call("GET", "/v1/nothing", who=asha)
check("An unknown address answers 404", unknown.status == 404 and unknown.code == "not_found", unknown.status)

print("\n--- Signing in")
PAGES = "https://payments.example.test"
# Whatever return_to says, they come back to a page of ours.
at = "/v1/auth"
for return_to, page in (("//evil.example", "/"), ("/history?mode=test", "/history?mode=test")):
    start = test(f"GET {at}/start", f"{at}/start?return_to={urllib.parse.quote(return_to, safe='')}", anonymous=None, ok=(303,), good=lambda a: a.headers["location"].startswith("https://accounts.example/authorize?") and "code_challenge=" in a.headers["location"]
                 and f"redirect_uri={urllib.parse.quote(PAGES + '/auth/callback', safe='')}" in a.headers["location"])
    state = re.search(r"state=([^&]+)", start.headers["location"]).group(1)
    cookie = start.headers["set-cookie"].split(";")[0]
    test(f"GET {at}/callback", f"{at}/callback?state={state}&code=code-asha-{state[:8]}", anonymous=None, ok=(303,), headers={"cookie": cookie}, good=lambda a: a.headers["location"] == PAGES + page,
         wrong=[("no state", None, 400, f"{at}/callback"), ("somebody else's state", None, 400, f"{at}/callback?state=other&code=code-asha-9"), ("cancelled", None, 400, f"{at}/callback?state={state}&error=access_denied")])
    stolen = call("GET", f"{at}/callback?state={state}&code=code-asha-{state[:8]}")
    check(f"{at}/callback without the browser's own cookie signs nobody in", 400 <= stolen.status < 500 and not stolen.headers["set-cookie"], stolen.status)
test("POST /v1/auth/slt", "/v1/auth/slt", {"slt": f"slt-asha-{uuid.uuid4().hex}"}, anonymous=None, good=lambda a: a.body["account"]["uuid"] == asha.uuid,
     wrong=[("missing", {}, {"invalid_input"}), ("wrong type", {"slt": 5}, {"invalid_input"}), ("not a token", {"slt": "bad"}, {"invalid_slt"}), ("too long", {"slt": LONG}, 401)])
test("GET /v1/me", "/v1/me", who=asha, strangers=[(bela, None), (SHOP, 401)], hidden=[asha.uuid], good=lambda a: a.body["account"]["uuid"] == asha.uuid and a.body["admin"] is False)
browser = {"cookie": f"sp_session={asha.token}; sp_accounts={bela.token}", "origin": "https://payments.example.test"}
test("GET /v1/auth/accounts", "/v1/auth/accounts", headers=browser, good=lambda a: [x["uuid"] for x in a.body["accounts"]] == [bela.uuid])
test("POST /v1/auth/switch", "/v1/auth/switch", {"account_uuid": bela.uuid}, headers=browser, good=lambda a: f"sp_session={bela.token}" in " ".join(a.headers.get_all("set-cookie")),
     wrong=[("missing", {}, {"sign_in_ended"}), ("wrong type", {"account_uuid": 5}, {"sign_in_ended"}), ("an account that is not signed in here", {"account_uuid": olga.uuid}, {"sign_in_ended"})])
test("GET /v1/auth/keep", "/v1/auth/keep?return_to=/budgets", anonymous=None, ok=(303,), headers=browser, good=lambda a: a.headers["location"] == PAGES + "/budgets" and [c.split(";")[0] for c in a.headers.get_all("set-cookie")] == browser["cookie"].split("; "))
read = [call("GET", "/v1/me", headers={**browser, "origin": origin}) for origin in (PAGES, "https://evil.example", "null")]
check("Only our own site reads an answer with the browser's cookie", [(a.status, a.headers["access-control-allow-origin"], a.headers["vary"]) for a in read] == [(200, PAGES, "Origin"), (200, None, "Origin"), (200, None, "Origin")], [a.headers["access-control-allow-origin"] for a in read])
foreign = [call("POST", "/v1/reports", {"message": "x"}, headers=h) for h in ({"cookie": f"sp_session={asha.token}"}, {"cookie": f"sp_session={asha.token}", "origin": "https://evil.example"})]
check("A change with the browser's cookie needs our own site as its origin", [a.code for a in foreign] == ["origin_required", "invalid_origin"], [a.code for a in foreign])
leaving = next(turn).sign_in("leaver")
test("POST /v1/auth/logout", "/v1/auth/logout", {}, leaving, good=lambda a: a.body == {"signed_out": True}, reads_body=False)
check("After signing out the session is over at both copies", [c.get("/v1/me", token=leaving.token).status for c in (one, two)] == [401, 401])

print("\n--- Adding money")
test("GET /v1/quote", "/v1/quote?cents=1000&country=IN", who=asha, good=lambda a: (a.body["paid_minor"], a.body["tax_minor"]) == (106200, 16200),
     wrong=[("missing", None, 422, "/v1/quote"), ("negative", None, 422, "/v1/quote?cents=-5&country=IN"), ("text", None, 422, "/v1/quote?cents=ten&country=IN"),
            ("country", None, 422, "/v1/quote?cents=5&country=India"), ("huge", None, 422, f"/v1/quote?cents={HUGE}&country=IN")])
topup = test("POST /v1/topups", "/v1/topups", {"cents": 10_000, "country": "IN"}, asha, strangers=[*not_manager, (SHOP, 401)],
             good=lambda a: a.body["paid"] is False and a.body["razorpay"]["amount"] == 1_062_000,
             wrong=[("missing", {"country": "IN"}, 422), ("text", {"cents": "10", "country": "IN"}, 422), ("part of a cent", {"cents": 100.5, "country": "IN"}, 422), ("zero", {"cents": 0, "country": "IN"}, 422), ("negative", {"cents": -5000, "country": "IN"}, 422),
                    ("huge", {"cents": HUGE, "country": "IN"}, 422), ("too big for a number", {"cents": 10**30, "country": "IN"}, 422), ("above one payment", {"cents": 9_000_000, "country": "IN"}, 422), ("country", {"cents": 1000, "country": "India"}, 422), ("country type", {"cents": 1000, "country": 5}, 422),
                    ("mode", {"cents": 1000, "country": "IN", "mode": "real"}, 422), ("mode type", {"cents": 1000, "country": "IN", "mode": True}, 422), ("unknown checkout", {"checkout_id": "chk_no", "country": "IN"}, 404),
                    ("approval without a phone number", {"cents": 1000, "country": "IN", "auto_topup": True}, 422), ("not yes or no", {"cents": 1000, "country": "IN", "contact": "+910000000000", "auto_topup": "yes"}, 422)])
TOPUP, ORDER = topup.body["topup"]["id"], topup.body["razorpay"]["order_id"]
test("GET /v1/topups/{id}", f"/v1/topups/{TOPUP}", who=asha, strangers=[(u, 404) for u in (bela, nova, olga, milo, uma)], good=lambda a: a.body["razorpay"]["order_id"] == ORDER, wrong=[("unknown", None, 404, "/v1/topups/top_no")])
test("GET /v1/topups", "/v1/topups", who=asha, strangers=[(bela, None), (uma, None), *not_manager], hidden=[TOPUP, asha.uuid], good=lambda a: [t["id"] for t in a.body["items"]] == [TOPUP], wrong=[("mode", None, 422, "/v1/topups?mode=real")])
PAYMENT = standin.pay(ORDER, "authorized")
sign = signed("TEST_KEY_SECRET", f"{ORDER}|{PAYMENT['id']}")
other_order = standin.pay(paid_in(rex.name and bela, 100)[1]["order_id"], "captured")
test("POST /v1/topups/{id}/confirm", f"/v1/topups/{TOPUP}/confirm", {"razorpay_payment_id": PAYMENT["id"], "razorpay_signature": sign}, asha, strangers=[(u, 404) for u in (bela, nova, olga)],
     good=lambda a: a.body["paid"] is True and a.body["newly_added"] is True,
     wrong=[("missing", {}, 422), ("wrong type", {"razorpay_payment_id": 5, "razorpay_signature": 5}, 422), ("not signed", {"razorpay_payment_id": PAYMENT["id"], "razorpay_signature": "0" * 64}, {"invalid_signature"}),
            ("another payment", {"razorpay_payment_id": other_order["id"], "razorpay_signature": sign}, {"invalid_signature"}), ("unknown", {"razorpay_payment_id": "x", "razorpay_signature": "x"}, 404, "/v1/topups/top_no/confirm")])
test("POST /v1/topups/{id}/check", f"/v1/topups/{TOPUP}/check", {}, asha, strangers=[(u, 404) for u in (bela, nova, olga)], good=lambda a: a.body["paid"] is True and a.body["newly_added"] is False, wrong=[("unknown", {}, 404, "/v1/topups/top_no/check")], reads_body=False)
balance = test("GET /v1/balance", "/v1/balance", who=asha, strangers=[(bela, None), (olga, None), (SHOP, 401)], hidden=[asha.uuid, "c:asha"], good=lambda a: a.body["spendable_cents"] == 10_000, wrong=[("mode", None, 422, "/v1/balance?mode=real")])
BALANCE = balance.body["balance_id"]
test("GET /v1/history", "/v1/history?limit=5", who=asha, strangers=[(bela, None), (uma, None)], hidden=[TOPUP, asha.uuid, BALANCE], good=lambda a: a.body["items"][0]["cents"] == 10_000, wrong=[("mode", None, 422, "/v1/history?mode=real")])
odd = [call("GET", f"/v1/history?limit={v}&before={v}", who=asha).status for v in ("-5", "abc", str(HUGE), str(10**30))]
check("Odd page sizes are answered", odd == [200] * 4, odd)

print("\n--- The same Idempotency-Key after signing in again")
KEY, ORDERED = "idas-first-order", {"cents": 900, "country": "IN", "mode": "test"}
pretend_of = lambda user: call("GET", "/v1/balance?mode=test", who=user).body["total_cents"]
ida = next(turn).sign_in("ida")
first = call("POST", "/v1/topups", ORDERED, ida, key=KEY)
call("POST", "/v1/auth/logout", {}, ida)
CHECKS = ("POST /v1/oauth/introspect", "GET /v1/userinfo", "GET /v1/integrations/silicon-payments/me")
def asking(*args, **kw):
    """The answer, and how often Accounts and Organizations were asked who this is."""
    earlier = standin.counts()
    answer, later = call(*args, **kw), standin.counts()
    return answer, [later.get(c, 0) - earlier.get(c, 0) for c in CHECKS]
nobody = {"ended": {"who": ida}, "made up": {"headers": {"authorization": "Bearer made-up"}}, "the account's id": {"headers": {"authorization": f"Bearer account:{ida.uuid}"}},
          "its old address": {"headers": {"authorization": f"account:{ida.uuid}"}}, "in a cookie": {"headers": {"cookie": f"sp_session=account:{ida.uuid}", "origin": PAGES}}, "none": {}}
refused = {what: asking("POST", "/v1/topups", ORDERED, key=KEY, **credential) for what, credential in nobody.items()}
check("Without a live sign-in nobody gets the saved answer, and Accounts is not asked", all(a.status == 401 and a.headers["idempotent-replayed"] is None and asked == [0, 0, 0] for a, asked in refused.values()), {k: (a.status, a.code, asked) for k, (a, asked) in refused.items()})
ida_again = next(turn).sign_in("ida")
again, asked_again = asking("POST", "/v1/topups", ORDERED, ida_again, key=KEY)
check("The same account signed in again gets the first answer, and nothing is added twice",
      ida_again.token != ida.token and first.body["paid"] is True and (again.status, again.body, again.headers["idempotent-replayed"]) == (first.status, first.body, "true") and pretend_of(ida_again) == 900, f"{pretend_of(ida_again)} cents")
by_cookie = call("POST", "/v1/topups", ORDERED, key=KEY, headers={"cookie": f"sp_session={ida_again.token}", "origin": PAGES})
check("So does its browser", by_cookie.body == first.body and by_cookie.headers["idempotent-replayed"] == "true" and pretend_of(ida_again) == 900, by_cookie.status)
other_body = call("POST", "/v1/topups", {**ORDERED, "cents": 901}, ida_again, key=KEY)
check("Another change with that key is still refused after signing in again", other_body.code == "idempotency_key_reused" and pretend_of(ida_again) == 900, other_body.code)
once = call("POST", "/v1/topups", ORDERED, bela, key=KEY)
check("Another account with the same key makes its own change", once.status == 200 and once.headers["idempotent-replayed"] is None and once.body["topup"]["id"] != first.body["topup"]["id"] and pretend_of(bela) == 900, once.status)
asked_for = {"kind": "money", "cents": 5, "mode": "test"}
nox = next(turn).sign_in("si.nox.ida")
theirs = [call("POST", "/v1/requests", asked_for, user, key="one-key") for user in (nox, ida_again)]
check("A Silicon and its custodian don't share keys", [a.headers["idempotent-replayed"] for a in theirs] == [None, None] and theirs[0].status == 200 and theirs[0].body != theirs[1].body, [(a.status, a.code) for a in theirs])
new, asked_new = asking("POST", "/v1/topups", ORDERED, ida_again)
check("Each change asks Accounts who it is once, and so does a retry", new.status == 200 and asked_new == asked_again == [1, 1, 1], (asked_new, asked_again))
both = call("POST", "/v1/topups", ORDERED, SHOP, key="proof-and-cookie", headers={"cookie": f"sp_session={ida_again.token}", "origin": PAGES})
check("An app's proof acts for the app alone, never for the account of a cookie next to it", both.status == 401 and pretend_of(ida_again) == 1800, both)
race = at_once(*[lambda user=user: next(turn).post("/v1/topups", {**ORDERED, "cents": 1000}, token=user.token, key="at-once") for user in (ida_again, next(turn).sign_in("ida"), next(turn).sign_in("ida"))])
check("Three sign-ins of one account that send the same key at once make one change", {a.status for a in race} <= {200, 409} and 200 in {a.status for a in race} and pretend_of(ida_again) == 2800, [a.status for a in race])
lost = call("POST", "/v1/nowhere", {}, key="nowhere")
check("A change at an unknown address answers 404, without a sign-in too", lost.status == 404 and lost.code == "not_found", lost.status)

print("\n--- Razorpay's messages")
TESTED.add("POST /v1/razorpay/webhook")


def message(event, payment, event_id=None, **kw):
    answer = razorpay_says(next(turn), event, payment, event_id or f"evt_{uuid.uuid4().hex}", **kw)
    EVERY[answer.status] += 1
    if answer.status >= 500:
        problems.append(f"{event} answered {answer}")
    return answer


def cents_of(user):
    return int(sql(f"SELECT COALESCE((SELECT cents FROM balances WHERE owner_id='{user.uuid}' AND mode='live'),0)"))


had = cents_of(asha)
fresh = call("POST", "/v1/topups", {"cents": 700, "country": "IN"}, asha).body
got = standin.pay(fresh["razorpay"]["order_id"], "captured")
before = sql(STATE)
refused = [message("payment.captured", got, signature=s) for s in ("0" * 64, "", signed("TEST_KEY_SECRET", "x"))]
nobodys = [message("payment.captured", {**got, "order_id": "order_unknown"}), message("payment.captured", {"id": "pay_x", "order_id": None})]
raw = b'{"event": "payment.captured"'
broken = next(turn).call("POST", "/v1/razorpay/webhook", raw=raw, key="", headers={"x-razorpay-signature": signed("TEST_WEBHOOK_SECRET", raw.decode())})
check("Not signed is refused, an order that isn't ours is ignored, broken JSON is refused: nothing changes",
      [a.code for a in refused] == ["invalid_signature"] * 3 and all(a.body == {"ignored": True} for a in nobodys) and broken.status == 422 and sql(STATE) == before, f"{[a.status for a in refused + nobodys]} {broken.status}")
lie = message("payment.captured", {**got, "amount": 10**9})
check("POST /v1/razorpay/webhook: signed adds what Razorpay's own record says, not what the message says", lie.body == {"handled": True, "paid": True} and cents_of(asha) == had + 700, f"{cents_of(asha) - had} cents")
again = [message(e, got) for e in ("payment.captured", "order.paid", "payment.authorized")]
check("Later messages about it add nothing", all(a.status == 200 for a in again) and cents_of(asha) == had + 700, f"{len(again)} more")
fresh = call("POST", "/v1/topups", {"cents": 700, "country": "IN"}, asha).body
down = standin.pay(fresh["razorpay"]["order_id"], "failed")
failed = message("payment.failed", down)
state = call("GET", f"/v1/topups/{fresh['topup']['id']}", who=asha).body["topup"]["status"]
check("A failed payment adds nothing", failed.status == 200 and state == "failed" and cents_of(asha) == had + 700, state)
second = standin.pay(fresh["razorpay"]["order_id"], "captured")
late = message("payment.captured", second)
check("A second try on the same order that worked is added", late.body["paid"] is True and cents_of(asha) == had + 1400, f"{cents_of(asha) - had} cents")
disputed = next(turn).sign_in("dora")
_, bad_payment = paid_in(disputed, 900)
message("payment.dispute.created", bad_payment)
check("A disputed payment freezes that balance", call("GET", "/v1/balance", who=disputed).body["frozen"] is True and call("GET", "/v1/balance", who=asha).body["frozen"] is False)

print("\n--- Selling: before the app is approved")
test("GET /v1/apps", "/v1/apps", who=arun, strangers=[(asha, None)], hidden=['"shop"'], good=lambda a: [x["app_id"] for x in a.body["items"]] == ["shop"])
test("GET /v1/apps/{app}/seller", "/v1/apps/shop/seller", who=SHOP, strangers=not_seller, good=lambda a: a.body["can_take_real_money"] is False, wrong=[("an app that does not exist", None, {"app_not_found", "not_an_author", "wrong_app"}, "/v1/apps/ghost/seller")])
early = call("POST", "/v1/apps/shop/products", {"name": "x", "cents": 5, "mode": "live"}, SHOP)
check("Before approval there is no real money", early.code == "seller_not_approved", early.code)
test("POST /v1/apps/{app}/seller/request", "/v1/apps/shop/seller/request", {"sells": "Credits"}, SHOP, strangers=not_seller, good=lambda a: a.body["status"] == "requested",
     wrong=[("missing", {}, 422), ("wrong type", {"sells": 5}, 422), ("kind", {"sells": "x", "kind": "bank"}, 422), ("too long", {"sells": LONG}, 422)])
test("POST /v1/apps/{app}/seller/agreement", "/v1/apps/shop/seller/agreement", {"accept": True}, arun, strangers=not_seller, wrong=[("missing", {}, 422), ("no", {"accept": False}, 422), ("wrong type", {"accept": "true"}, 422)])
not_admin = [(asha, {"admin_only"}), (nova, {"admin_only"}), (olga, {"admin_only"}), (arun, {"admin_only"}), (SHOP, 401)]
why = {"reason": "A test"}
no_reason = [("no reason", {}, 422), ("reason type", {"reason": 5}, 422), ("reason too long", {"reason": LONG}, 422)]
test("POST /v1/admin/sellers/{app}/{action}", "/v1/admin/sellers/shop/approve", why, admin, strangers=not_admin, wrong=[*no_reason, ("unknown action", why, 422, "/v1/admin/sellers/shop/explode"), ("unknown app", why, 404, "/v1/admin/sellers/ghost/approve"), ("not paused", why, 409, "/v1/admin/sellers/shop/resume")])
moves = [call("POST", f"/v1/admin/sellers/{app}/{action}", why, admin).status for app, action in (("shop", "pause"), ("shop", "resume"), ("shop", "freeze-payouts"), ("shop", "unfreeze-payouts"))]
check("An admin pauses, resumes, freezes and unfreezes a seller", moves == [200] * 4, moves)

print("\n--- Selling")
test("PUT /v1/apps/{app}/seller/checkout-style", "/v1/apps/shop/seller/checkout-style", {"name": "The Shop", "colors": {"primary": "#1A2B3C"}}, SHOP, strangers=not_seller, good=lambda a: a.body["branding"]["name"] == "The Shop",
     wrong=[("too long", {"name": "x" * 301}, 422), ("not a colour", {"colors": {"primary": "red"}}, 422), ("colour type", {"colors": {"primary": 5}}, 422)])
wrong_price = [("no name", {"cents": 500}, 422), ("no price", {"name": "x"}, 422), ("price as text", {"name": "x", "cents": "500"}, 422), ("zero", {"name": "x", "cents": 0}, 422), ("negative", {"name": "x", "cents": -500}, 422), ("huge", {"name": "x", "cents": HUGE}, 422),
               ("name type", {"name": 5, "cents": 500}, 422), ("name too long", {"name": LONG, "cents": 500}, 422), ("description too long", {"name": "x", "description": LONG, "cents": 500}, 422), ("kind", {"name": "x", "cents": 5, "kind": "gift"}, 422), ("a subscription without a period", {"name": "x", "cents": 5, "kind": "subscription"}, 422),
               ("period", {"name": "x", "cents": 5, "kind": "subscription", "period": "day"}, 422), ("mode", {"name": "x", "cents": 5, "mode": "real"}, 422), ("mode type", {"name": "x", "cents": 5, "mode": 5}, 422)]
product = test("POST /v1/apps/{app}/products", "/v1/apps/shop/products", {"name": "Credits", "cents": 500}, SHOP, strangers=not_seller, wrong=wrong_price, good=lambda a: a.body["product"]["mode"] == "live").body["product"]["id"]
call("GET", "/v1/apps/rival/seller", who=RIVAL)
test("PATCH /v1/apps/{app}/products/{id}", f"/v1/apps/shop/products/{product}", {"description": "Used as you work"}, SHOP, strangers=[*not_seller], wrong=[("price", {"cents": 1}, {"price_is_fixed"}), ("unknown", {"name": "x"}, 404, "/v1/apps/shop/products/prod_no"), ("name too long", {"name": LONG}, 422), ("not yes or no", {"active": "no"}, 422)])
check("Another app can't change it through its own address", call("PATCH", f"/v1/apps/rival/products/{product}", {"name": "stolen"}, RIVAL).status == 404)
test("GET /v1/apps/{app}/products", "/v1/apps/shop/products", who=SHOP, strangers=not_seller, good=lambda a: [p["id"] for p in a.body["items"]] == [product], wrong=[("mode", None, 422, "/v1/apps/shop/products?mode=real")])
checkout = test("POST /v1/apps/{app}/checkouts", "/v1/apps/shop/checkouts", {"product_id": product, "customer": "c:asha", "metadata": {"order": "1"}}, SHOP, strangers=not_seller,
                wrong=[*wrong_price, ("unknown product", {"product_id": "prod_no"}, 404), ("unknown customer", {"product_id": product, "customer": "c:nobody"}, 404), ("customer", {"product_id": product, "customer": "nobody"}, 422), ("url", {"product_id": product, "success_url": "javascript:alert(1)"}, 422)],
                good=lambda a: a.body["checkout"]["customer"] == asha.uuid).body["checkout"]["id"]
test("GET /v1/apps/{app}/checkouts", "/v1/apps/shop/checkouts", who=SHOP, strangers=not_seller, good=lambda a: len(a.body["items"]) == 1)
test("GET /v1/apps/{app}/checkouts/{id}", f"/v1/apps/shop/checkouts/{checkout}", who=arun, strangers=not_seller, wrong=[("unknown", None, 404, "/v1/apps/shop/checkouts/chk_no")])
check("Another app can't read it through its own address", call("GET", f"/v1/apps/rival/checkouts/{checkout}", who=RIVAL).status == 404)
hook = test("PUT /v1/apps/{app}/webhook", "/v1/apps/shop/webhook", {"url": "http://standin:9000/seller/hook"}, SHOP, strangers=not_seller, good=lambda a: a.body["secret"].startswith("whsec_"),
            wrong=[("missing", {}, 422), ("type", {"url": 5}, 422), ("not a url", {"url": "nowhere"}, 422), ("not http", {"url": "ftp://example.test"}, 422), ("too long", {"url": "https://example.test/" + LONG}, 422), ("not yes or no", {"url": "http://standin:9000/seller/hook", "rotate": "yes"}, 422)])
SECRET = hook.body["secret"]
test("GET /v1/apps/{app}/webhook", "/v1/apps/shop/webhook", who=SHOP, strangers=not_seller, good=lambda a: a.body["webhook"]["url"].endswith("/seller/hook") and "whsec_" not in a.raw)

print("\n--- Budgets and limits")
missing = [("mode", {"mode": "real"}, 422), ("mode type", {"mode": 5}, 422)]
test("PUT /v1/budgets/{holder}", "/v1/budgets/si:nova", {"cents": 3000, "kind": "set_aside"}, asha, strangers=[(bela, {"not_your_silicon"}), (nova, {"carbon_only"}), (milo, 403), (olga, {"not_a_member"})],
     good=lambda a: a.body["left_cents"] == 3000 and a.body["balance_cents"] == cents_of(asha),
     wrong=[("missing", {}, 422), ("text", {"cents": "30"}, 422), ("negative", {"cents": -5}, 422), ("huge", {"cents": HUGE}, 422), ("kind", {"cents": 5, "kind": "gift"}, 422), ("cadence", {"cents": 5, "cadence": "daily"}, 422), ("limit", {"cents": 5, "max_payment_cents": -1}, 422),
            ("limit type", {"cents": 5, "approval_above_cents": "x"}, 422), ("more than the balance, set aside", {"cents": 90_000_000, "kind": "set_aside"}, 402), ("a Carbon", {"cents": 5}, {"not_your_silicon"}, "/v1/budgets/c:bela"), ("somebody else's Silicon", {"cents": 5}, {"not_your_silicon"}, "/v1/budgets/si:kit"),
            ("unknown", {"cents": 5}, 404, "/v1/budgets/si:nobody"), ("not an id", {"cents": 5}, 422, "/v1/budgets/nobody"), *[(w, {"cents": 5, **b}, c) for w, b, c in missing]])
for action in ("pause", "resume", "take-back"):
    test("POST /v1/budgets/{holder}/{action}", f"/v1/budgets/si:nova/{action}", {}, asha, strangers=[(bela, 404), (nova, {"carbon_only"}), (milo, {"org_admin_only"}), (olga, 404)],
         wrong=[("unknown action", {}, 422, "/v1/budgets/si:nova/explode"), ("no budget", {}, 404, f"/v1/budgets/si:rex/{action}"), *missing])
call("PUT", "/v1/budgets/si:nova", {"cents": 3000, "kind": "shared"}, asha)
call("PUT", "/v1/budgets/si:rex", {"cents": 1000, "kind": "set_aside"}, asha)
test("PATCH /v1/limits", "/v1/limits", {"allow_passing": True, "max_payment_cents": 2000, "approval_above_cents": 1000}, asha, strangers=not_manager,
     wrong=[("negative", {"max_payment_cents": -5}, 422), ("text", {"approval_above_cents": "5"}, 422), ("not yes or no", {"allow_passing": "yes"}, 422), *missing], good=lambda a: a.body["limits"]["allow_passing"] is True)
test("GET /v1/budgets", "/v1/budgets", who=asha, strangers=[(bela, None), (uma, None), *not_manager], hidden=["si:nova", "si:rex"], good=lambda a: {b["holder_id"] for b in a.body["items"]} == {"si:nova", "si:rex"}, wrong=[("mode", None, 422, "/v1/budgets?mode=real")])
test("GET /v1/people", "/v1/people?ids=c:asha,si:nova,c:nobody", who=bela, good=lambda a: len(a.body["items"]) == 2 and "email" not in a.raw and "example.test" not in a.raw)
test("POST /v1/budget/pass", "/v1/budget/pass", {"to": "si:rex", "cents": 200}, nova, strangers=[(asha, {"not_a_budget_holder"}), (kit, {"not_same_custodian"})], good=lambda a: a.body["passed_cents"] == 200,
     wrong=[("missing", {"cents": 5}, 422), ("negative", {"to": "si:rex", "cents": -5}, 422), ("huge", {"to": "si:rex", "cents": HUGE}, 422), ("more than it has", {"to": "si:rex", "cents": 90_000}, 402), ("to itself", {"to": "si:nova", "cents": 5}, 403), ("somebody else's Silicon", {"to": "si:kit", "cents": 5}, {"not_same_custodian"}), ("a Carbon", {"to": "c:asha", "cents": 5}, 403)])

print("\n--- Paying")
shown = test("GET /v1/checkouts/{id}", f"/v1/checkouts/{checkout}", anonymous=None, good=lambda a: a.body["funding"] == {"signed_in": False, "sign_in_url": f"{PAGES}/auth/start?return_to=/checkout/{checkout}"} and a.body["checkout"]["cents"] == 500, wrong=[("unknown", None, 404, "/v1/checkouts/chk_no")])
had = cents_of(asha)
paid = test("POST /v1/checkouts/{id}/pay", f"/v1/checkouts/{checkout}/pay", {}, asha, strangers=[(bela, {"checkout_for_someone_else"}), (nova, {"checkout_for_someone_else"}), (SHOP, 401)], good=lambda a: a.body["paid"] is True and cents_of(asha) == had - 500,
            wrong=[("unknown", {}, 404, "/v1/checkouts/chk_no/pay"), ("as a Silicon with real money", {"as": "si:nova"}, {"test_mode_only"})]).body["payment"]["id"]
twice = call("POST", f"/v1/checkouts/{checkout}/pay", {}, asha)
check("Paid is paid: a second payment is refused", 400 <= twice.status < 500 and cents_of(asha) == had - 500, twice.code)


def new_checkout(**fields):
    return call("POST", "/v1/apps/shop/checkouts", {"name": "Something", "cents": 400, **fields}, SHOP).body["checkout"]["id"]


# Every key is written out here, so a new column of the table can't reach a buyer or a stranger without this failing.
SHOWN = {"id", "app_id", "mode", "name", "description", "cents", "kind", "period", "status", "success_url", "cancel_url", "expires_at"}
OUTSIDE, FUNDING = {"checkout", "seller", "always_shown", "funding"}, {"signed_in", "account", "kind", "pays_from", "have_cents", "covered", "short_cents", "for_another_account", "can_add_money", "country", "min_charge_cents"}
LOOK = {"app_id", "name", "logo_url", "homepage_url", "colors", "font_family", "heading_font_family", "text", "button", "given"}
PRIVATE = {"metadata": {"note": "only-the-seller"}, "success_url": "https://shop.example/thanks", "cancel_url": "https://shop.example/back"}


def sees(checkout, who, customer=None, another=False, more=()):
    """What is wrong with what `who` gets of this checkout: the keys, whose it is, and what only the seller may read."""
    a = call("GET", f"/v1/checkouts/{checkout}", who=who)
    f, signed_in = a.body["funding"], isinstance(who, User)
    right = (set(a.body) == OUTSIDE | set(more) and set(a.body["checkout"]) == SHOWN | ({"customer"} if customer else set()) and a.body["checkout"].get("customer") == customer and set(a.body["seller"]) == LOOK
             and set(f) == (FUNDING if signed_in else {"signed_in", "sign_in_url"}) and f.get("for_another_account", False) is another and not any(x in a.raw for x in ("only-the-seller", "metadata", product, paid)))
    return [] if right else [f"{who if who is None or isinstance(who, str) else who.name}: {a}"]


for_nova, for_milo = (new_checkout(**PRIVATE, mode="test", customer=c) for c in ("si:nova", "c:milo"))
live_nova, for_all = new_checkout(**PRIVATE, customer="si:nova"), new_checkout(**PRIVATE, kind="subscription", period="month")
off = [*sees(checkout, None), *sees(checkout, bela, another=True), *sees(checkout, asha, asha.uuid),
       *sees(for_nova, None), *sees(for_nova, SHOP), *sees(for_nova, nova, nova.uuid), *sees(for_nova, asha, nova.uuid), *sees(for_nova, bela, another=True), *sees(for_nova, rex, another=True),
       *sees(live_nova, nova, nova.uuid), *sees(live_nova, asha, another=True), *sees(for_milo, olga, milo.uuid), *sees(for_milo, uma, another=True), *sees(for_milo, asha, another=True),
       *sees(for_all, None, more=["mandate"]), *sees(for_all, bela, more=["mandate"])]
check("A checkout shows exactly the documented fields: its customer only to that account and, in test mode, to who can pay as it", not off, "; ".join(off)[:1500])
theirs = call("GET", f"/v1/apps/shop/checkouts/{for_nova}", who=SHOP).body["checkout"]
check("The seller still reads its own notes and the customer", theirs["metadata"] == PRIVATE["metadata"] and theirs["customer"] == nova.uuid)

race = new_checkout()
both = at_once(*[lambda c=c: c.post(f"/v1/checkouts/{race}/pay", token=asha.token) for c in (one, two) * 4])
check("8 payments of one checkout at the same moment at both copies: paid once", [a.status for a in both].count(200) == 1 and cents_of(asha) == had - 900, sorted(a.status for a in both))
test("GET /v1/payments/{id}", f"/v1/payments/{paid}", who=asha, strangers=[(u, 404) for u in (bela, nova, olga, milo)], good=lambda a: a.body["payment"]["cents"] == 500 and "fee_cents" not in a.raw, wrong=[("unknown", None, 404, "/v1/payments/pay_no")])
test("GET /v1/payments", "/v1/payments", who=asha, strangers=[(bela, None), (nova, None), (olga, None)], hidden=[paid], good=lambda a: len(a.body["items"]) == 2 and "fee_cents" not in a.raw, wrong=[("mode", None, 422, "/v1/payments?mode=real")])
over, above = call("POST", f"/v1/checkouts/{new_checkout(cents=2500)}/pay", {}, nova), new_checkout(cents=1500)
asks = call("POST", f"/v1/checkouts/{above}/pay", {}, nova)
check("A Silicon over its limit is refused, and above the approval amount it becomes a request", over.code == "over_limit" and asks.status == 202 and asks.body["needs_approval"] is True, f"{over.code}, {asks.status}")
REQUEST = asks.body["request"]["id"]
money = test("POST /v1/requests", "/v1/requests", {"kind": "money", "cents": 500, "note": "For the report"}, nova, strangers=[(asha, {"not_a_budget_holder"}), (olga, {"not_a_budget_holder"})], good=lambda a: a.body["request"]["status"] == "open",
             wrong=[("missing", {}, 422), ("kind", {"kind": "gift", "cents": 5}, 422), ("no amount", {"kind": "money"}, 422), ("negative", {"kind": "money", "cents": -5}, 422), ("huge", {"kind": "money", "cents": HUGE}, 422), ("no checkout", {"kind": "payment"}, 422), ("unknown checkout", {"kind": "payment", "checkout_id": "chk_no"}, 404),
                    ("note too long", {"kind": "money", "cents": 5, "note": LONG}, 422), ("mode", {"kind": "money", "cents": 5, "mode": "real"}, 422)]).body["request"]["id"]
test("GET /v1/requests", "/v1/requests?status=open", who=asha, strangers=[(bela, None), (rex, None), (uma, None)], hidden=[REQUEST, money], good=lambda a: {r["id"] for r in a.body["items"]} == {REQUEST, money}, wrong=[("mode", None, 422, "/v1/requests?mode=real")])
had = cents_of(asha)
test("POST /v1/requests/{id}/answer", f"/v1/requests/{REQUEST}/answer", {"answer": "approve", "note": "Fine"}, asha, strangers=[(bela, 404), (nova, {"carbon_only"}), (olga, 404), (milo, {"org_admin_only"})],
     wrong=[("missing", {}, 422), ("unknown answer", {"answer": "maybe"}, 422), ("type", {"answer": 5}, 422), ("unknown", {"answer": "decline"}, 404, "/v1/requests/req_no/answer"), ("nothing to buy", {"answer": "buy"}, {"nothing_to_buy"}, f"/v1/requests/{money}/answer"),
            ("huge", {"answer": "give", "cents": HUGE}, 422, f"/v1/requests/{money}/answer"), ("note too long", {"answer": "decline", "note": LONG}, 422)],
     good=lambda a: a.body["request"]["status"] == "approved" and cents_of(asha) == had - 1500)
gives = call("POST", f"/v1/requests/{money}/answer", {"answer": "give"}, asha)
closed = call("POST", f"/v1/requests/{money}/answer", {"answer": "decline"}, asha)
check("Giving the money raises the budget, and an answered request is closed", gives.body["result"]["left_cents"] == 3000 - 200 - 1500 + 500 and closed.code == "request_closed", gives.body["result"]["left_cents"])

print("\n--- Subscriptions")
SUBSCRIPTION = {"kind": "subscription", "period": "month"}
sub = call("POST", f"/v1/checkouts/{new_checkout(name='Pro', cents=600, **SUBSCRIPTION)}/pay", {}, asha).body["subscription"]["id"]
test("GET /v1/subscriptions", "/v1/subscriptions", who=asha, strangers=[(bela, None), (nova, None), (uma, None)], hidden=[sub], good=lambda a: [s["id"] for s in a.body["items"]] == [sub] and "rzp_" not in a.raw, wrong=[("mode", None, 422, "/v1/subscriptions?mode=real")])
test("POST /v1/subscriptions/{id}/cancel", f"/v1/subscriptions/{sub}/cancel", {}, asha, strangers=[(u, 404) for u in (bela, nova, olga, milo)], good=lambda a: a.body["subscription"]["cancel_at_period_end"] is True, wrong=[("unknown", {}, 404, "/v1/subscriptions/sub_no/cancel")], reads_body=False)
sub2 = call("POST", f"/v1/checkouts/{new_checkout(name='Pro', cents=600, **SUBSCRIPTION)}/pay", {}, asha).body["subscription"]["id"]
test("GET /v1/apps/{app}/subscriptions", "/v1/apps/shop/subscriptions?status=active", who=SHOP, strangers=not_seller, good=lambda a: {s["id"] for s in a.body["items"]} == {sub, sub2} and "rzp_" not in a.raw and "balance_id" not in a.raw)
test("POST /v1/apps/{app}/subscriptions/{id}/cancel", f"/v1/apps/shop/subscriptions/{sub}/cancel", {"immediately": True, "reason": "Closed"}, SHOP, strangers=not_seller, good=lambda a: a.body["subscription"]["status"] == "cancelled", wrong=[("unknown", {}, 404, "/v1/apps/shop/subscriptions/sub_no/cancel"), ("reason too long", {"reason": LONG}, 422), ("not yes or no", {"immediately": "yes"}, 422)])
check("Another app can't cancel or renew it", [call("POST", f"/v1/apps/rival/subscriptions/{sub2}/{do}", {}, RIVAL).status for do in ("cancel", "renew")] == [404, 404])
practice = call("POST", "/v1/apps/shop/checkouts", {"name": "Try", "cents": 300, "mode": "test", **SUBSCRIPTION}, SHOP).body["checkout"]["id"]
pretend = call("POST", "/v1/topups", {"cents": 1000, "country": "IN", "mode": "test"}, asha)
declined = call("POST", "/v1/topups", {"cents": 1000, "country": "IN", "mode": "test", "test_card": "declined"}, asha)
check("Test mode: pretend money is there at once, and a pretend card can be declined", pretend.body["paid"] is True and declined.body["paid"] is False and cents_of(asha) < 20_000, f"{pretend.status}, {declined.status}")
test_sub = call("POST", f"/v1/checkouts/{practice}/pay", {}, asha).body["subscription"]["id"]
test("POST /v1/apps/{app}/subscriptions/{id}/renew", f"/v1/apps/shop/subscriptions/{test_sub}/renew", {}, SHOP, strangers=not_seller, good=lambda a: a.body["result"]["status"] == "renewed", wrong=[("a live one", {}, {"not_renewable"}, f"/v1/apps/shop/subscriptions/{sub2}/renew"), ("unknown", {}, 404, "/v1/apps/shop/subscriptions/sub_no/renew"), ("not yes or no", {"fail": 1}, 422)])

print("\n--- Sales, refunds, earnings")
test("GET /v1/apps/{app}/payments", "/v1/apps/shop/payments?customer=c:asha", who=SHOP, strangers=not_seller, good=lambda a: paid in a.raw, wrong=[("customer", None, 422, "/v1/apps/shop/payments?customer=nobody"), ("unknown customer", None, 404, "/v1/apps/shop/payments?customer=c:nobody")])
test("GET /v1/apps/{app}/payments/{id}", f"/v1/apps/shop/payments/{paid}", who=arun, strangers=not_seller, good=lambda a: a.body["payment"]["earning_cents"] == 487, wrong=[("unknown", None, 404, "/v1/apps/shop/payments/pay_no")])
had = cents_of(asha)
test("POST /v1/apps/{app}/payments/{id}/refund", f"/v1/apps/shop/payments/{paid}/refund", {"cents": 100, "reason": "Half used"}, SHOP, strangers=not_seller, good=lambda a: a.body["payment"]["refunded_cents"] == 100 and cents_of(asha) == had + 100,
     wrong=[("zero", {"cents": 0}, 422), ("negative", {"cents": -5}, 422), ("text", {"cents": "all"}, 422), ("huge", {"cents": HUGE}, 422), ("more than was paid", {"cents": 501}, {"refund_too_large"}), ("unknown", {}, 404, "/v1/apps/shop/payments/pay_no/refund"), ("reason too long", {"cents": 5, "reason": LONG}, 422)])
check("Another app can't read or refund it", [call("GET", f"/v1/apps/rival/payments/{paid}", who=RIVAL).status, call("POST", f"/v1/apps/rival/payments/{paid}/refund", {}, RIVAL).status] == [404, 404] and cents_of(asha) == had + 100)
rush = at_once(*[lambda c=c: c.post(f"/v1/apps/shop/payments/{paid}/refund", proof="shop") for c in (one, two) * 3])
check("6 refunds of the rest at the same moment: refunded once", [a.status for a in rush].count(200) == 1 and cents_of(asha) == had + 500, sorted(a.status for a in rush))
test("GET /v1/apps/{app}/refunds", "/v1/apps/shop/refunds", who=SHOP, strangers=not_seller, good=lambda a: sorted(r["cents"] for r in a.body["items"]) == [100, 400])
test("GET /v1/apps/{app}/customers", "/v1/apps/shop/customers", who=SHOP, strangers=not_seller, good=lambda a: {c["id"] for c in a.body["items"]} == {"c:asha", "si:nova"} and "example.test" not in a.raw)
test("GET /v1/apps/{app}/customers/{account}", "/v1/apps/shop/customers/c:asha", who=SHOP, strangers=not_seller, good=lambda a: a.body["status"] == "subscribed" and "example.test" not in a.raw, wrong=[("not an id", None, 422, "/v1/apps/shop/customers/nobody"), ("unknown", None, 404, "/v1/apps/shop/customers/c:nobody")])
test("GET /v1/apps/{app}/analytics", "/v1/apps/shop/analytics?days=7", who=SHOP, strangers=not_seller, good=lambda a: a.body["totals"]["payments"] == 5)
odd = [call("GET", f"/v1/apps/shop/analytics?days={v}", who=SHOP).status for v in ("-5", "abc", str(HUGE))]
check("Odd numbers of days are answered", odd == [200] * 3, odd)
test("GET /v1/apps/{app}/earnings", "/v1/apps/shop/earnings", who=SHOP, strangers=not_seller, good=lambda a: a.body["pending_cents"] > 0 and a.body["available_cents"] == 0)
DETAILS = {"legal_name": "Shop LLP", "country": "IN", "bank": {"account_number": "000111222333", "ifsc": "TEST0000001"}, "tax": {"pan": "ABCDE1234F"}}
wrong_details = [("missing", {"legal_name": "x"}, 422), ("no bank", {"legal_name": "x", "country": "IN"}, 422), ("no PAN", {**DETAILS, "tax": {}}, 422), ("bank type", {**DETAILS, "bank": "HDFC"}, 422), ("country type", {**DETAILS, "country": 5}, 422), ("not a country code", {**DETAILS, "country": "India"}, 422), ("name too long", {**DETAILS, "legal_name": LONG}, 422)]
test("GET /v1/apps/{app}/payouts/quote", "/v1/apps/shop/payouts/quote?country=US", who=SHOP, strangers=not_seller, good=lambda a: a.body["method"] == "wire" and a.body["can_request"] is False, wrong=[("no country", None, 422, "/v1/apps/shop/payouts/quote"), ("country", None, 422, "/v1/apps/shop/payouts/quote?country=India")])
poor = call("POST", "/v1/apps/shop/payouts", DETAILS, SHOP)
check("A payout below the least amount is refused", poor.code == "below_minimum", poor.code)
test("PUT /v1/apps/{app}/payout-details", "/v1/apps/shop/payout-details", DETAILS, SHOP, strangers=not_seller, wrong=[*wrong_details, ("nothing", {}, 422)], good=lambda a: "000111222333" not in a.raw and "ABCDE1234F" not in a.raw)
test("GET /v1/apps/{app}/payout-details", "/v1/apps/shop/payout-details", who=SHOP, strangers=not_seller, good=lambda a: a.body["details"]["legal_name"] == "Shop LLP" and "000111222333" not in a.raw)
odd_bank = call("PUT", "/v1/apps/rival/payout-details", {**DETAILS, "bank": {"account_number": "12ü€😀", "ifsc": "x"}}, RIVAL)
read = call("GET", "/v1/apps/rival/payout-details", who=RIVAL)
check("Bank details in any script can be saved and read", odd_bank.status in (200, 422) and read.status == 200, f"{odd_bank.status}, {read.status}")
paid_in(asha, 30_000)
for _ in range(3):
    assert call("POST", f"/v1/checkouts/{new_checkout(cents=9000)}/pay", {}, asha).status == 200
    sql("SET session_replication_role=replica; UPDATE earnings SET available_at=1 WHERE app_id='shop' AND mode='live'")
    asked = (test("POST /v1/apps/{app}/payouts", "/v1/apps/shop/payouts", {}, SHOP, strangers=not_seller, wrong=[("details type", {"legal_name": 5}, 422), *wrong_details[1:]], good=lambda a: a.body["payout"]["status"] == "requested" and "000111222333" not in a.raw)
             if "POST /v1/apps/{app}/payouts" not in TESTED else call("POST", "/v1/apps/shop/payouts", {}, SHOP))
    OUT = asked.body["payout"]["id"]
    if "POST /v1/admin/payouts/{id}/{action}" not in TESTED:
        test("POST /v1/admin/payouts/{id}/{action}", f"/v1/admin/payouts/{OUT}/approve", why, admin, strangers=not_admin, good=lambda a: a.body["status"] == "approved",
             wrong=[("unknown", why, 404, "/v1/admin/payouts/out_no/approve"), ("unknown action", why, 422, f"/v1/admin/payouts/{OUT}/explode"), ("paid without a reference", why, 422, f"/v1/admin/payouts/{OUT}/pay"), ("declined without a reason", {}, 422, f"/v1/admin/payouts/{OUT}/decline")])
        done = call("POST", f"/v1/admin/payouts/{OUT}/pay", {"bank_reference": "UTR1"}, admin)
        late = call("POST", f"/v1/admin/payouts/{OUT}/decline", why, admin)
        check("Paid is paid: it can't be declined afterwards", done.body["status"] == "paid" and late.code == "wrong_status", late.code)
    else:
        back = call("POST", f"/v1/admin/payouts/{OUT}/decline", why, admin)
        left = call("GET", "/v1/apps/shop/earnings", who=SHOP).body["available_cents"]
        assert back.body["status"] == "declined" and left == asked.body["payout"]["cents"], (back, left)
check("A declined payout returns to the earnings", True, f"{left} cents")
test("GET /v1/apps/{app}/payouts", "/v1/apps/shop/payouts", who=SHOP, strangers=not_seller, good=lambda a: len(a.body["items"]) == 3 and "details" not in a.body["items"][0])

print("\n--- Webhooks to the seller")
test("POST /v1/apps/{app}/webhook/test", "/v1/apps/shop/webhook/test", {}, SHOP, strangers=not_seller, reads_body=False)
nowhere = call("POST", "/v1/apps/rival/webhook/test", {}, RIVAL)
standin.set(hook_fails=2)
standin.reset()
sql("UPDATE deliveries SET status='delivered' WHERE type<>'ping'")
seen = []
for _ in range(4):
    call("POST", "/v1/dev/tick")
    seen.append(sql("SELECT status||' '||attempts FROM deliveries WHERE type='ping'"))
    sql("UPDATE deliveries SET next_at=1 WHERE status='pending'")
tries = standin.log("webhook")
right = [t for t in tries if t["signature"] == "v1=" + hmac.new(SECRET.encode(), f"{t['timestamp']}.{t['body']}".encode(), hashlib.sha256).hexdigest()]
check("A seller's server that fails twice and then answers gets the same event three times, each signed, and then no more",
      nowhere.code == "no_webhook" and len(tries) == len(right) == 3 and len({t["event"] for t in tries}) == 1 and seen == ["pending 1", "pending 2", "delivered 3", "delivered 3"], f"{seen}, {len(right)} signed")
delivery = test("GET /v1/apps/{app}/deliveries", "/v1/apps/shop/deliveries?limit=5", who=SHOP, strangers=not_seller, good=lambda a: a.body["items"][0]["type"] == "ping").body["items"][0]["id"]
test("POST /v1/apps/{app}/deliveries/{id}/replay", f"/v1/apps/shop/deliveries/{delivery}/replay", {}, SHOP, strangers=not_seller, wrong=[("unknown", {}, 404, "/v1/apps/shop/deliveries/dlv_no/replay")], reads_body=False)
check("Another app can't replay it", call("POST", f"/v1/apps/rival/deliveries/{delivery}/replay", {}, RIVAL).status == 404)

nul = [call("POST", "/v1/apps/shop/products", {"name": "a\0b", "cents": 5}, SHOP).status, call("POST", "/v1/apps/shop/checkouts", {"name": "x", "cents": 5, "metadata": {"a": ["\0"]}}, SHOP).status,
       call("GET", "/v1/topups/top%00", who=asha).status, call("GET", "/v1/people?ids=c:a%00", who=asha).status]
check("Characters the database can't keep are refused, in a text, inside metadata, in a path and in a query", nul == [422] * 4, nul)

print("\n--- Orgs")
paid_in(olga, 8000)
test("GET /v1/org/members", "/v1/org/members", who=olga, strangers=[(asha, {"org_admin_only"}), (milo, {"org_admin_only"}), (nova, {"org_admin_only"}), (uma, None)], hidden=[milo.uuid], good=lambda a: len(a.body["items"]) == 2)
test("PUT /v1/org/gstin", "/v1/org/gstin", {"gstin": "29ABCDE1234F1Z5"}, olga, strangers=not_manager, wrong=[("missing", {}, 422), ("type", {"gstin": 5}, 422), ("too short", {"gstin": "29A"}, 422), ("too long", {"gstin": LONG}, 422)])
call("PUT", "/v1/budgets/c:milo", {"cents": 1000}, olga)
check("A member spends from the org's budget", call("POST", f"/v1/checkouts/{new_checkout(cents=300)}/pay", {}, milo).status == 200 and cents_of(asha) and int(sql("SELECT cents FROM balances WHERE owner_id='org_acme' AND mode='live'")) == 7700)
test("GET /v1/org/spending", "/v1/org/spending?days=7", who=olga, strangers=[(uma, None), *not_manager], hidden=["c:milo"], good=lambda a: a.body["by_member"][0]["label"] == "c:milo", wrong=[("mode", None, 422, "/v1/org/spending?mode=real")])
test("POST /v1/org/app-funds", "/v1/org/app-funds", {"app_id": "shop", "cents": 2000}, olga, strangers=[(asha, {"org_only"}), *not_manager], good=lambda a: a.body["balance_cents"] == 5700,
     wrong=[("missing", {}, 422), ("negative", {"app_id": "shop", "cents": -5}, 422), ("huge", {"app_id": "shop", "cents": HUGE}, 422), ("more than the balance", {"app_id": "shop", "cents": 90_000}, 402), ("unknown app", {"app_id": "ghost", "cents": 5}, 404), *[(w, {"app_id": "shop", "cents": 5, **b}, c) for w, b, c in missing]])
test("GET /v1/apps/{app}/org-funds", "/v1/apps/shop/org-funds", who=SHOP, strangers=not_seller, good=lambda a: a.body["items"][0]["cents"] == 2000)
test("POST /v1/apps/{app}/org-funds/{org}/charge", "/v1/apps/shop/org-funds/org_acme/charge", {"cents": 500, "description": "Seats", "member": "c:milo"}, SHOP, strangers=not_seller, good=lambda a: a.body["fund_left_cents"] == 1500,
     wrong=[("missing", {"cents": 5}, 422), ("negative", {"cents": -5, "description": "x"}, 422), ("more than it was given", {"cents": 5000, "description": "x"}, 402), ("another org", {"cents": 5, "description": "x"}, 402, "/v1/apps/shop/org-funds/org_umbrella/charge"), ("unknown member", {"cents": 5, "description": "x", "member": "c:nobody"}, 404), ("too long", {"cents": 5, "description": LONG}, 422)])
check("Another app can't charge what this one was given", call("POST", "/v1/apps/rival/org-funds/org_acme/charge", {"cents": 5, "description": "x"}, RIVAL).status in (402, 403))
test("POST /v1/org/app-funds/{app_id}/take-back", "/v1/org/app-funds/shop/take-back", {}, olga, strangers=not_manager, good=lambda a: a.body["taken_back_cents"] == 1500, wrong=missing)

print("\n--- Auto top-up")
test("PUT /v1/auto-topup", "/v1/auto-topup", {"cents": 2000, "country": "IN"}, asha, strangers=not_manager, good=lambda a: a.body["auto_topup"]["status"] == "pending",
     wrong=[("missing", {"country": "IN"}, 422), ("negative", {"cents": -5, "country": "IN"}, 422), ("huge", {"cents": HUGE, "country": "IN"}, 422), ("above the bank's limit", {"cents": 90_000, "country": "IN"}, {"over_bank_limit"}), ("country", {"cents": 2000, "country": "US"}, {"approval_not_available"})])
paid_in(asha, 2000, auto_topup=True, autopay="card", contact="+910000000000")
test("GET /v1/auto-topup", "/v1/auto-topup", who=asha, strangers=[(bela, None), (uma, None), *not_manager], hidden=["token_", '"cents": 2000'], good=lambda a: a.body["auto_topup"]["status"] == "active" and "rzp_" not in a.raw)

print("\n--- Every step of the timer")
late_sub = sub2
NOW = "extract(epoch FROM now())::bigint"
sql(f"UPDATE outbox SET sent_at=1 WHERE sent_at IS NULL; UPDATE deliveries SET status='delivered'; UPDATE budgets SET cadence='monthly',period='2000-01' WHERE holder='{rex.uuid}' AND status<>'removed';"
    f"UPDATE requests SET expires_at=1 WHERE id=(SELECT id FROM requests WHERE status='open' LIMIT 1);"
    f"UPDATE auto_topups SET next_at={NOW}+3600,reminded_for=NULL WHERE status='active'; UPDATE subscriptions SET period_end={NOW}+3600,reminded_for=NULL WHERE id='{late_sub}'")
open_request = call("POST", "/v1/requests", {"kind": "money", "cents": 50}, nova).body["request"]["id"]
old_checkout, old_flow = new_checkout(), call("GET", "/v1/auth/start")
sql(f"UPDATE requests SET expires_at=1 WHERE id='{open_request}'; UPDATE checkouts SET expires_at=1 WHERE id='{old_checkout}'; UPDATE oauth_flows SET created_at=1")
lost = call("POST", "/v1/topups", {"cents": 1100, "country": "IN"}, asha).body
standin.pay(lost["razorpay"]["order_id"], "captured")
sql(f"UPDATE topups SET created_at=created_at-600 WHERE id='{lost['topup']['id']}'")
standin.reset()
had = cents_of(asha)
first = call("POST", "/v1/dev/tick").body
TESTED.add("POST /v1/dev/tick")
check("Requests nobody answered close", sql(f"SELECT status FROM requests WHERE id='{open_request}'") == "closed")
check("Checkouts nobody paid expire", sql(f"SELECT status FROM checkouts WHERE id='{old_checkout}'") == "expired")
check("Sign-ins nobody finished are forgotten", sql("SELECT count(*) FROM oauth_flows") == "0")
check("Monthly budgets are filled", sql(f"SELECT period FROM budgets WHERE holder='{rex.uuid}' AND status<>'removed'") == time.strftime("%Y-%m", time.gmtime()))
check("Money of a top-up whose browser never came back is added", sql(f"SELECT status FROM topups WHERE id='{lost['topup']['id']}'") == "paid" and cents_of(asha) >= had + 1100 - 1000)
told = collections.Counter(e["type"] for e in standin.log("ting"))
check("The day before a renewal and an auto top-up they are told", told["silicon-payments.renewalTomorrow"] == 1 and told["silicon-payments.autoTopupTomorrow"] == 1, dict(told))
emails = [e for e in standin.log("email") if e["to"] == "asha@example.test"]
check("Carbons are also told by email", len(emails) >= 2, len(emails))
sql(f"UPDATE auto_topups SET next_at={NOW}-5 WHERE status='active'; UPDATE subscriptions SET period_end={NOW}-5 WHERE id='{late_sub}'")
had = cents_of(asha)
standin.reset()
call("POST", "/v1/dev/tick")
call("POST", "/v1/dev/tick")
check("A due subscription renews from the balance, and a due auto top-up is charged once", len(standin.log("charge")) == 1 and cents_of(asha) == had + 2000 - 600, f"{len(standin.log('charge'))} charge, {cents_of(asha) - had:+} cents")
standin.set(charge_status="failed")
poor = next(turn).sign_in("poor")
paid_in(poor, 600)
broke = call("POST", f"/v1/checkouts/{new_checkout(cents=600, **SUBSCRIPTION)}/pay", {}, poor).body["subscription"]["id"]
sql(f"UPDATE subscriptions SET period_end={NOW}-5,rzp_customer_id='cust_x',rzp_token_id='token_x',mandate_currency='INR',mandate_max_minor=10000000 WHERE id='{broke}'")
for _ in range(3):
    call("POST", "/v1/dev/tick")
overdue = sql(f"SELECT status FROM subscriptions WHERE id='{broke}'")
charges = len([c for c in standin.log("charge") if c["notes"].get("subscription_id") == broke])
sql(f"UPDATE subscriptions SET past_due_since=past_due_since-4*86400,period_end=period_end-4*86400 WHERE id='{broke}'")
call("POST", "/v1/dev/tick")
check("A renewal nobody can pay is charged once, becomes past due, and ends after 3 days", overdue == "past_due" and charges == 1 and sql(f"SELECT status FROM subscriptions WHERE id='{broke}'") == "cancelled", f"{overdue}, {charges} charge")
# That one has a card's approval with a limit, and `reminded_for` is given a value: nothing of it may reach the seller. Every key is written out, so a new column can't either.
SOLD = {"id", "app_id", "mode", "product_id", "name", "cents", "period", "subscriber", "subscriber_id", "subscriber_kind", "via_budget", "status", "cancel_at_period_end", "period_start", "period_end",
        "past_due_since", "cancelled_at", "cancel_reason", "metadata", "created_at"}
sql(f"UPDATE subscriptions SET reminded_for=5 WHERE id='{broke}'")
events = {e["type"]: json.loads(e["body"])["data"] for e in rows(f"SELECT type,body FROM deliveries WHERE type LIKE 'subscription.%' AND type<>'subscription.renewed' AND body LIKE '%{broke}%' ORDER BY seq")}
check("The seller's subscription events hold exactly the documented fields", set(events) == {"subscription.created", "subscription.past_due", "subscription.cancelled"} and all(set(d) == SOLD and d["subscriber_id"] == "c:poor" for d in events.values()), {k: sorted(set(d) ^ SOLD) for k, d in events.items()})
reads = {"list": next(s for s in call("GET", "/v1/apps/shop/subscriptions?limit=500", who=SHOP).body["items"] if s["id"] == broke), "customer": call("GET", "/v1/apps/shop/customers/c:poor", who=SHOP).body["subscriptions"][0],
         "cancel": call("POST", f"/v1/apps/shop/subscriptions/{broke}/cancel", {}, SHOP).body["subscription"], "renew": call("POST", f"/v1/apps/shop/subscriptions/{test_sub}/renew", {"fail": True}, SHOP).body["subscription"]}
more = {"list": {"subscriber_name"}}
check("So do the seller's own reads, and the list adds the subscriber's name", all(set(s) == SOLD | more.get(k, set()) for k, s in reads.items()), {k: sorted(set(s) ^ SOLD) for k, s in reads.items()})
own = [call("GET", "/v1/subscriptions", who=poor).body["items"][0], call("POST", f"/v1/subscriptions/{broke}/cancel", {}, poor).body["subscription"]]
check("The subscriber still sees what its own page shows", all({"via_budget", "renews_from_card_or_upi", "subscriber_id", "period_end", "past_due_since", "cancelled_at"} <= set(s) for s in own) and own[0]["seller_name"] == "The Shop", [sorted(s) for s in own])
standin.set(charge_status="captured")
standin.reset()
test("DELETE /v1/auto-topup", "/v1/auto-topup", None, asha, strangers=not_manager, good=lambda a: a.body == {"auto_topup": {"status": "off"}})
call("POST", "/v1/dev/tick")
check("An approval that is no longer needed is ended at Razorpay", len(standin.log("token_ended")) == 1 and sql("SELECT count(*) FROM rzp_revocations") == "0", len(standin.log("token_ended")))
test("DELETE /v1/apps/{app}/webhook", "/v1/apps/shop/webhook", None, SHOP, strangers=not_seller, good=lambda a: a.body == {"removed": True})
test("POST /v1/reports", "/v1/reports", {"message": "Something is odd"}, nova, wrong=[("missing", {}, 422), ("type", {"message": 5}, 422), ("too long", {"message": LONG}, 422)], good=lambda a: a.body["report_id"].startswith("rep_"))

print("\n--- Admins")
test("GET /v1/admin/overview", "/v1/admin/overview", who=admin, strangers=not_admin, good=lambda a: a.body["totals"]["payments"] > 5)
LISTS = ["topups", "payments", "subscriptions", "refunds", "requests", "payouts", "sellers", "balances", "budgets", "history", "admin-actions", "reconciliations"]
test("GET /v1/admin/list/{what}", "/v1/admin/list/payouts", who=admin, strangers=not_admin, good=lambda a: a.body["items"][0]["details"]["legal_name"] == "Shop LLP", wrong=[("unknown", None, 422, "/v1/admin/list/passwords")])
lists = {what: call("GET", f"/v1/admin/list/{what}?limit=3", who=admin).status for what in LISTS}
check("Every admin list is answered", set(lists.values()) == {200}, lists)
test("GET /v1/admin/economics", "/v1/admin/economics", who=admin, strangers=not_admin, wrong=[("mode", None, 422, "/v1/admin/economics?mode=real")])
sale = sql("SELECT id FROM payments WHERE mode='live' AND kind='one_time' AND refunded_cents=0 ORDER BY cents DESC LIMIT 1")
test("POST /v1/admin/payments/{id}/reverse", f"/v1/admin/payments/{sale}/reverse", {**why, "cents": 100}, admin, strangers=not_admin, wrong=[*no_reason, ("zero", {**why, "cents": 0}, 422), ("negative", {**why, "cents": -5}, 422), ("huge", {**why, "cents": HUGE}, 422), ("too much", {**why, "cents": 9_999_999}, 409), ("unknown", why, 404, "/v1/admin/payments/pay_no/reverse")])
test("POST /v1/admin/subscriptions/{id}/refund", f"/v1/admin/subscriptions/{sub2}/refund", why, admin, strangers=not_admin, wrong=[*no_reason, ("unknown", why, 404, "/v1/admin/subscriptions/sub_no/refund")], good=lambda a: a.body["subscription"]["status"] == "cancelled")
BELA = sql(f"SELECT id FROM balances WHERE owner_id='{bela.uuid}' AND mode='live'")
standin.reset()
test("POST /v1/admin/balances/{id}/refund-unused", f"/v1/admin/balances/{BELA}/refund-unused", {**why, "cents": 1000}, admin, strangers=not_admin, wrong=[*no_reason, ("more than there is", {**why, "cents": 90_000}, 422), ("negative", {**why, "cents": -5}, 422), ("unknown", why, 404, "/v1/admin/balances/bal_no/refund-unused")])
check("The unused money was sent back once", len(standin.log("refund")) and sum(r["amount"] for r in standin.log("refund")) == 106_200, f"{sum(r['amount'] for r in standin.log('refund'))} paise")
standin.set(refund_status="refused")
had = cents_of(bela)
refused = next(turn).post(f"/v1/admin/balances/{BELA}/refund-unused", {**why, "cents": 500}, token=admin.token)
check("When Razorpay refuses to send it back, the money returns to the balance", refused.code == "gateway_refused" and cents_of(bela) == had, f"{refused.status} {refused.code}")
standin.set(refund_status="processed")


def two_parts(name, **settings):
    """A Carbon who added 2500 and then 500, of which 1000 go back: 500 of each, the newest first."""
    user = next(turn).sign_in(name)
    paid_in(user, 2500)
    sql(f"UPDATE topups SET paid_at=paid_at-60 WHERE actor='{user.uuid}'")
    paid_in(user, 500)
    standin.set(**settings)
    standin.reset()
    balance, key = sql(f"SELECT id FROM balances WHERE owner_id='{user.uuid}' AND mode='live'"), str(uuid.uuid4())
    return user, lambda: next(turn).post(f"/v1/admin/balances/{balance}/refund-unused", {**why, "cents": 1000}, token=admin.token, key=key, timeout=90)


def sent_once(what, user, first, again, code, cents):
    refunds = [r["amount"] for r in standin.log("refund")]
    lines = rows(f"SELECT kind,cents FROM history WHERE balance_id=(SELECT id FROM balances WHERE owner_id='{user.uuid}' AND mode='live') AND kind LIKE 'balance_refund%' ORDER BY id")
    added = int(sql(f"SELECT sum(cents-refunded_cents) FROM topups WHERE actor='{user.uuid}'"))
    check(what, first.status == 409 and first.code == code and len(first.body["error"]["data"]["sent"]) == 1 and first.body["error"]["data"]["not_sent_cents"] == 500 and (again.status, again.body) == (first.status, first.body)
          and refunds == [53_100] and cents_of(user) == added == cents, f"{first.code}, sent {refunds} paise, balance {cents_of(user)}, again {again.status} {again.headers['idempotent-replayed']}, history {[(x['kind'], x['cents']) for x in lines]} {'' if first.code == code else first}")


user, refund_1000 = two_parts("rosa", refunds_left=1)
sent_once("A refund in two parts whose second part Razorpay refuses: the first is sent once, also after a repeat", user, refund_1000(), refund_1000(), "refund_incomplete", 2500)
user, refund_1000 = two_parts("dana", refunds_left=None, refund_wait=2)
with concurrent.futures.ThreadPoolExecutor(1) as pool:
    running = pool.submit(refund_1000)
    while not standin.log("refund"):
        time.sleep(0.05)
    with without_database():
        time.sleep(9)
    first = running.result()
sent_once("The same when the database is away after the first part", user, first, refund_1000(), "refund_incomplete", 2500)
user, refund_1000 = two_parts("lost", refunds_left=1, refund_wait=0)
sql("CREATE FUNCTION refuse() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE 'refused by the test'; END $$; CREATE TRIGGER refuse BEFORE INSERT ON history FOR EACH ROW WHEN (NEW.kind='balance_refund_reversed') EXECUTE FUNCTION refuse()")
first = refund_1000()
sql("DROP TRIGGER refuse ON history")
sent_once("The same when the second part can't be returned to the balance either: the answer says how much is missing", user, first, refund_1000(), "refund_not_returned", 2000)
check("That is an error in the log, for a person to put right", first.body["error"]["data"]["missing_cents"] == 500 and any("return it by hand" in line for c in (one, two) for line in subprocess.run(["docker", "logs", c.name], capture_output=True, text=True).stdout.splitlines()))
standin.set(refunds_left=None, refund_wait=0)
test("POST /v1/admin/balances/{id}/{action}", f"/v1/admin/balances/{BELA}/freeze", why, admin, strangers=not_admin, wrong=[*no_reason, ("unknown action", why, 422, f"/v1/admin/balances/{BELA}/explode"), ("unknown", why, 404, "/v1/admin/balances/bal_no/freeze")])
frozen = call("POST", "/v1/topups", {"cents": 1000, "country": "IN"}, bela)
call("POST", f"/v1/admin/balances/{BELA}/unfreeze", why, admin)
check("No money can be added to a frozen balance", frozen.code == "balance_frozen", frozen.code)
BUDGET = sql(f"SELECT id FROM budgets WHERE holder='{nova.uuid}' AND status<>'removed'")
test("POST /v1/admin/budgets/{id}/{action}", f"/v1/admin/budgets/{BUDGET}/freeze", why, admin, strangers=not_admin, wrong=[*no_reason, ("unknown action", why, 422, f"/v1/admin/budgets/{BUDGET}/explode"), ("unknown", why, 404, "/v1/admin/budgets/bud_no/freeze")])
check("A frozen budget can't be spent", call("POST", f"/v1/checkouts/{new_checkout(cents=50)}/pay", {}, nova).code == "budget_frozen")
call("POST", "/v1/budgets/si:rex/remove", {}, asha)
check("Removing a budget returns what was set aside", sql(f"SELECT count(*) FROM budgets WHERE holder='{rex.uuid}' AND status<>'removed'") == "0")

print("\n--- The demo shop")
demo = f"/v1/apps/demo:{asha.uuid}"
sold = call("GET", f"{demo}/products", who=asha)
others = [call(m, f"{demo}/{p}", b, who).code for m, p, b, who in (("GET", "products", None, bela), ("POST", "checkouts", {"name": "x", "cents": 5}, bela), ("GET", "payments", None, nova))]
no = [call(m, f"{demo}/{p}", b, asha).code for m, p, b in (("POST", "seller/request", {"sells": "x"}), ("PUT", "payout-details", DETAILS), ("PUT", "webhook", {"url": "https://example.test"}), ("GET", "products?mode=live", None))]
check("Everybody has one of their own, others can't open it, and it never takes real money", len(sold.body["items"]) == 3 and others == ["not_your_demo"] * 3 and no == ["demo_only"] * 4, f"{others} {no}")

print("\n--- When Accounts is asked whether a sign-in is live")
# Each copy remembers by itself, so all of this goes to one of them, and `live` counts its questions.
def live(*args, **kw):
    earlier = standin.counts().get(CHECKS[0], 0)
    answer = one.call(*args, **kw)
    return answer, standin.counts().get(CHECKS[0], 0) - earlier
def remembered(user):
    """The copy knows this sign-in, and doesn't ask about it again to read."""
    one.get("/v1/balance", token=user.token)
    return live("GET", "/v1/me", token=user.token)[1] == 0
def at(route):
    method, path = route.split()
    return method, re.sub(r"\{\w+\}", "none", path)
OUTSIDE = {"POST /v1/auth/slt", "POST /v1/auth/logout", "POST /v1/auth/switch", "POST /v1/razorpay/webhook", "POST /v1/dev/clock", "POST /v1/dev/tick"}
CHANGES = sorted(r for r in ROUTES if not r.startswith("GET ") and r not in OUTSIDE)
OPEN = {f"GET {p}" for p in ("/healthz", "/health", "/readyz", "/v1/meta", "/v1/auth/start", "/v1/auth/callback", "/v1/auth/keep", "/v1/auth/accounts", "/v1/dev/outbox")}
check("Every GET that knows who is calling only reads, but for those that need no live sign-in", {r for r in ROUTES if r.startswith("GET ")} == READS | OPEN and not READS & OPEN, sorted({r for r in ROUTES if r.startswith("GET ")} ^ (READS | OPEN)))

for name, pages in (("asha", ("me", "balance", "subscriptions", "history", "requests?status=open", "budgets", "topups", "payments", "auto-topup", "quote?cents=500&country=IN")),
                    ("arun", ("me", "apps", *(f"apps/shop/{p}" for p in ("seller", "products", "payments", "customers", "earnings", "payouts", "deliveries", "webhook", "analytics"))))):
    fresh, earlier = one.sign_in(name), standin.counts()
    first = at_once(*[lambda p=p: one.get(f"/v1/{p}", token=fresh.token) for p in pages])
    between = standin.counts()
    then = at_once(*[lambda p=p: one.get(f"/v1/{p}", token=fresh.token) for p in pages])
    cost = [[b.get(c, 0) - a.get(c, 0) for c in CHECKS] for a, b in ((earlier, between), (between, standin.counts()))]
    check(f"{len(pages)} reads of a page at once as {name} ask once whether the sign-in is live, and the next {len(pages)} not at all", {a.status for a in first + then} == {200} and [c[0] for c in cost] == [1, 0], f"live, profile, org: {cost}")

vera = one.sign_in("vera")
known = remembered(vera)
asked = {r: live(*at(r), token=vera.token, **({} if r in READS else {"body": {}})) for r in sorted(READS) + CHANGES}
costs = {r: n for r, (_, n) in asked.items() if n != (0 if r in READS else 1)}
check(f"With a remembered sign-in each of the {len(CHANGES)} changes asks live, and none of the {len(READS)} reads", known and not costs and all(a.status < 500 for a, _ in asked.values()), costs or {a.status for a, _ in asked.values()})

tess = one.sign_in("si.tess")
assert call("PUT", "/v1/budgets/si:tess", {"mode": "test", "cents": 500, "kind": "shared", "cadence": "monthly"}, asha).status == 200
known = one.get("/v1/balance?mode=test", token=tess.token).status == 200 and remembered(tess)
sql(f"UPDATE budgets SET period='2000-01',spent_cents=300 WHERE holder='{tess.uuid}'")
filled = [live("GET", "/v1/balance?mode=test", token=tess.token) for _ in range(2)]
check("A read that has to fill a monthly budget first asks live, and only then", known and [(a.status, n) for a, n in filled] == [(200, 1), (200, 0)]
      and sql(f"SELECT spent_cents FROM budgets WHERE holder='{tess.uuid}'") == "0" and sql(f"SELECT count(*) FROM history WHERE kind='budget_filled' AND subject='{tess.uuid}'") == "1", [(a.status, n) for a, n in filled])

def refuses(user, status):
    """Every change, right now and at this copy: what isn't answered with `status` after asking live, or leaves something behind."""
    before, answers = sql(STATE), {r: live(*at(r), body={}, token=user.token) for r in CHANGES}
    kept = sql(f"SELECT count(*) FROM operations WHERE scope='account:{user.uuid}'")
    # A question that gets no answer is asked again a few times.
    return {r: (a.status, n) for r, (a, n) in answers.items() if a.status != status or n < 1 or n > 1 and status != 503} or (sql(STATE) != before or kept != "0") and "something was saved"
una = one.sign_in("una")
known = remembered(una)
standin.sign_out(una)
wrong = refuses(una, 401)
check("Right after a sign-out no change is accepted", known and not wrong, wrong)
check("And what was remembered is forgotten: a read asks again", live("GET", "/v1/me", token=una.token)[0].status == 401)

standin.set(feed="down")
zoe, yara = one.sign_in("zoe"), one.sign_in("yara")
known = remembered(zoe) and remembered(yara)
standin.sign_out(zoe)
wrong = refuses(zoe, 401)
check("Nor while sign-outs aren't pushed", known and not wrong, wrong)
standin.set(accounts="down")
wrong = [refuses(user, 503) for user in (yara, zoe)]
down = one.post("/v1/topups", ORDERED, token=yara.token, key=KEY)
reading = one.get("/v1/me", token=yara.token)
check("While Accounts is down every change answers 503, also with a remembered sign-in", wrong == [False, False] and down.code == reading.code == "accounts_unavailable" and down.status == reading.status == 503, f"{wrong} {down} {reading}")
standin.set(accounts="up", feed="up")
later = one.post("/v1/topups", ORDERED, token=yara.token, key=KEY)
check("And afterwards the same key works", later.status == 200 and not later.headers["idempotent-replayed"], later)

print("\n--- Development only")
test("GET /v1/dev/outbox", "/v1/dev/outbox", anonymous=None)
clock = [c.post("/v1/dev/clock", {"advance_days": 1}).body["offset_seconds"] for c in (one, two)] + [c.post("/v1/dev/clock", {"reset": True}).body["offset_seconds"] for c in (one, two)]
TESTED.add("POST /v1/dev/clock")
check("POST /v1/dev/clock", clock == [86400, 86400, 0, 0], clock)
# Only in the closed network, so a copy with production's settings can't reach anybody, whatever it tries.
docker("run", "-d", "--name", f"{NAME}-production", "--network", f"{NAME}-closed", "--network-alias", "production", "--read-only", "-e", "PAYMENTS_DATABASE_URL=postgres://nobody@127.0.0.1/none", "-e", "PAYMENTS_APP_SECRET=x", "-e", f"PAYMENTS_ENCRYPTION_KEY={'A' * 43}=",
       "-e", "RAZORPAY_KEY_ID=rzp_live_madeup", "-e", "RAZORPAY_KEY_SECRET=madeup", "-e", "RAZORPAY_WEBHOOK_SECRET=madeup", "-e", "PAYMENTS_TIMER=off", docker("inspect", "-f", "{{.Config.Image}}", one.name), "serve")
closed = [a[0] for a in inside(("production", "GET", "/healthz", 20), ("production", "POST", "/v1/dev/tick", 0), ("production", "POST", "/v1/dev/clock", 0), ("production", "GET", "/v1/dev/outbox", 0))]
docker("rm", "-f", f"{NAME}-production")
check("In production none of them exists, whether somebody set PAYMENTS_ENVIRONMENT or forgot it", closed == [200, 404, 404, 404], closed)

print("\n--- Afterwards")
sql("UPDATE outbox SET next_at=1 WHERE sent_at IS NULL; UPDATE deliveries SET next_at=1 WHERE status='pending'")
report = test("POST /v1/admin/reconcile", "/v1/admin/reconcile", {}, admin, strangers=not_admin, wrong=[("not a day", {"day": "yesterday"}, 422)], repeat=False)
# Two things are this test's own doing: a second payment of one order, and the refund whose part could not be returned.
found = sorted((p["problem"], p.get("payment_id")) for p in report.body["report"]["problems"])
missing_part = sql(f"SELECT rzp_payment_id FROM topups WHERE actor='{user.uuid}' AND cents=2500")
wanted = sorted([("Razorpay took two payments for one top-up, and only one was added", other_order["id"]), ("Razorpay and we don't show the same amount sent back", missing_part)])
check("The books add up and Razorpay's record matches ours, but for the two mistakes this test made: the daily check names both", found == wanted, json.dumps(report.body["report"])[:900])
missing_tests = sorted(ROUTES - TESTED)
check(f"Every one of the {len(ROUTES)} routes in the code was tested", not missing_tests and len(ROUTES) > 70, missing_tests)
check("Nothing was tested that is not in the code", not TESTED - ROUTES, sorted(TESTED - ROUTES))
check("No answer was 500 or more", not problems, f"{sum(EVERY.values())} calls, {dict(sorted(EVERY.items()))} {problems[:8] if problems else ''}")
strays = [k for k in standin.counts() if k.startswith("unknown")]
check("The server asked its neighbours nothing the stand-in does not know", not strays, strays)
check_logs([one.name, two.name], allowed=("disputed", "refused by the test", "return it by hand", "Our records do not match Razorpay's"))
finish()
