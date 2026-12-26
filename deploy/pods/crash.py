"""The checks of crash.sh. There is one copy, with its timed work on as in production. It is killed with SIGKILL at the worst
moment, its container is removed, and a new one starts with only the database. two_copies.py does c. with a second copy
that carries on; here nobody does."""
import http.client
import threading
import time

from pods import NAME, Server, StandIn, check, check_log_lines, confirm, docker, finish, razorpay_says, rows, sql, stack

standin, one, logs = StandIn(), Server("copy-1"), []
assert standin.ready(path="/control/counts") and one.ready()
one.get("/v1/apps/shop/seller", proof="shop")
sql("UPDATE sellers SET status='approved',agreement_at=1 WHERE app_id='shop'")


def kill():
    docker("kill", one.name)
    logs.extend(docker("logs", one.name).splitlines())
    docker("rm", one.name)


def again():
    global one
    stack("start_copy 1")
    one = Server("copy-1")
    assert one.ready()


def in_the_middle(call, reached):
    """Starts the call, kills the copy as soon as the stand-in has seen `reached`, and gives back what the caller was told."""
    told = []

    def ask():
        try:
            told.append(call())
        except (OSError, http.client.HTTPException):
            pass

    thread = threading.Thread(target=ask, daemon=True)
    thread.start()
    until = time.monotonic() + 45
    while not standin.log(reached):
        assert time.monotonic() < until, f"Razorpay never saw: {reached}"
        time.sleep(0.03)
    kill()
    thread.join(20)
    return told


def tick():
    """A whole pass of the timed work, from start to end."""
    answer = one.post("/v1/dev/tick", timeout=90)
    assert answer.status == 200, answer


def topup(user, cents, status):
    started = one.post("/v1/topups", {"cents": cents, "country": "IN"}, token=user.token)
    assert started.status == 200, started
    return started.body["topup"]["id"], standin.pay(started.body["razorpay"]["order_id"], status)


def balance(user):
    """What they have, how often money was added, and what the history adds up to."""
    b = rows(f"SELECT b.id,b.cents,(SELECT count(*) FROM history h WHERE h.balance_id=b.id AND h.cents>0) AS added,(SELECT COALESCE(sum(h.cents),0) FROM history h WHERE h.balance_id=b.id) AS sum "
             f"FROM balances b WHERE owner_id='{user.uuid}' AND mode='live'")[0]
    assert b["cents"] == b["sum"], b
    return b


# ------------------------------------------------------------------ a
print("\n--- a. While it handles a payment message, and Razorpay is slow")
asha = one.sign_in("asha")
paid, payment = topup(asha, 1000, "authorized")
standin.reset()
standin.set(delay_ms=2500)
told = in_the_middle(lambda: razorpay_says(one, "payment.authorized", payment, "evt_a"), "capture")
standin.set(delay_ms=0)
before = sql(f"SELECT status FROM topups WHERE id='{paid}'")
check("a Killed after Razorpay took the money and before we wrote it down: Razorpay got no answer, and nothing is added yet", not told and before == "created" and balance(asha)["cents"] == 0, f"{before}, {balance(asha)['cents']} cents")
again()
answers = [razorpay_says(one, "payment.authorized", payment, "evt_a"), razorpay_says(one, "payment.captured", payment, "evt_a2"), razorpay_says(one, "payment.authorized", payment, "evt_a")]
b, taken = balance(asha), [e["done"] for e in standin.log("capture")]
check("a The message comes again, three times: the money is there once, and was taken once", [a.status for a in answers] == [200] * 3 and (b["cents"], b["added"]) == (1000, 1) and taken.count(True) == 1, f"{b['cents']} cents, added {b['added']} time, {taken.count(True)} capture")

# ------------------------------------------------------------------ b
print("\n--- b. After the customer paid, before any message, and none ever comes")
bela = one.sign_in("bela")
paid, payment = topup(bela, 1000, "captured")
kill()
sql(f"UPDATE topups SET created_at=created_at-300 WHERE id='{paid}'")  # five minutes later
again()
until = time.monotonic() + 40
while balance(bela)["cents"] == 0 and time.monotonic() < until:
    time.sleep(0.3)
b = balance(bela)
check("b The server finds the payment by itself, without being asked", (b["cents"], b["added"]) == (1000, 1), f"{b['cents']} cents")
tick()
tick()
b = balance(bela)
check("b Two more passes: still once", (b["cents"], b["added"]) == (1000, 1), f"{b['cents']} cents, added {b['added']} time")

# ------------------------------------------------------------------ c
print("\n--- c. While a renewal is charged")
rita = one.sign_in("rita")
first, payment = topup(rita, 700, "captured")
assert confirm(one, rita, first, payment).body["paid"] is True
checkout = one.post("/v1/apps/shop/checkouts", {"name": "Pro", "cents": 700, "kind": "subscription", "period": "month"}, proof="shop").body["checkout"]["id"]
sub = one.post(f"/v1/checkouts/{checkout}/pay", token=rita.token).body["subscription"]["id"]
sql(f"UPDATE topups SET created_at=created_at-86400 WHERE id='{first}';"
    f"UPDATE subscriptions SET period_end=extract(epoch FROM now())::bigint-5,rzp_customer_id='cust_x',rzp_token_id='token_x',mandate_currency='INR',mandate_max_minor=10000000 WHERE id='{sub}'")
standin.reset()
standin.set(charge_wait=8, charge_status="created")
in_the_middle(lambda: one.post("/v1/dev/tick", timeout=60), "charge")
standin.set(charge_wait=0)
again()
tick()
tick()
state = sql(f"SELECT status FROM subscriptions WHERE id='{sub}'")
asked = [len(standin.log(what)) for what in ("order", "charge")]
check("c Killed while Razorpay was charging, started again, three passes: no second charge, and nobody is past due", asked == [1, 1] and state == "active", f"{asked[0]} order, {asked[1]} charge, {state}")
charge = standin.log("charge")[0]["payment"]
standin.post("/control/payment", {"id": charge, "status": "captured"})
sql(f"UPDATE topups SET created_at=created_at-300 WHERE subscription_id='{sub}' AND status='created'")
tick()
tick()
renewed = rows(f"SELECT status,(period_end-extract(epoch FROM now())::bigint)/86400 AS days,(SELECT count(*) FROM topups WHERE rzp_payment_id='{charge}' AND status='paid') AS paid,"
               f"(SELECT count(*) FROM payments WHERE subscription_id=s.id) AS payments FROM subscriptions s WHERE id='{sub}'")[0]
b = balance(rita)
check("c When Razorpay shows the money it is added once and pays one renewal", renewed["paid"] == 1 and renewed["payments"] == 2 and renewed["days"] > 26 and b["cents"] == 0 and len(standin.log("charge")) == 1, f"{renewed}, {b['cents']} cents left")
standin.set(charge_status="captured")

# ------------------------------------------------------------------ d
print("\n--- d. While a refund is sent")
admin = one.sign_in("admin")
lost = {}
for name, status, seen, at_razorpay in (("dana", "processed", "refund", 1), ("rosa", "lost", "refund_lost", 0)):
    user = one.sign_in(name)
    paid, payment = topup(user, 1000, "captured")
    assert confirm(one, user, paid, payment).body["paid"] is True
    refund = lambda key: one.post(f"/v1/admin/balances/{balance(user)['id']}/refund-unused", {"reason": "They asked", "cents": 1000}, token=admin.token, key=key, timeout=60)
    standin.reset()
    standin.set(refund_status=status, refund_wait=8)
    told = in_the_middle(lambda: refund(f"refund-{name}"), seen)
    standin.set(refund_status="processed", refund_wait=0)
    again()
    tick()
    repeated, new = refund(f"refund-{name}"), refund(f"refund-{name}-new")
    made, b = len(standin.log("refund")), balance(user)
    what = "Razorpay has done it" if at_razorpay else "Razorpay has not done it"
    check(f"d Killed while a refund was sent, and {what}: a repeat with the same key sends nothing, and neither does a new one", not told and made == at_razorpay and repeated.code == "in_progress" and new.status in (409, 422) and b["cents"] == 0,
          f"{made} at Razorpay, repeat: {repeated.code}, new key: {new.code}, balance {b['cents']}")
    lost[name] = payment["id"]
day = sql("SELECT to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD')")
report = one.post("/v1/admin/reconcile", {"day": day}, token=admin.token, timeout=60).body["report"]
problems = [(p["problem"], p.get("payment_id"), p.get("at_razorpay"), p.get("recorded")) for p in report["problems"]]
check("The daily check names exactly the refund that Razorpay never made, and everything else adds up", len(problems) == 1 and problems[0][1:3] == (lost["rosa"], 0) and problems[0][3] > 0, f"{problems}, {report['matched']} payments match, books {report['books']}")

logs.extend(docker("logs", one.name).splitlines())
check_log_lines(logs, allowed=("Our records do not match Razorpay's",))
finish()
