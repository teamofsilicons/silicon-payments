"""The checks of two-copies.sh, which starts Postgres first. The numbers 1 to 6 are those in deploy/pods/README.md."""
import collections
import http.client
import itertools
import json
import os
import re
import subprocess
import threading
import time
import urllib.parse
import uuid

from pods import (HERE, NAME, TOKENS, Server, StandIn, at_once, check, check_log_lines, confirm, docker, finish, razorpay_says, rows, sql, stack, without_database)

PRICE = 700
LOGS = []
STARTED = time.monotonic()


def part(title):
    print(f"\n--- {title} ({time.monotonic() - STARTED:.0f} s)", flush=True)


def keep_logs(name):
    out = subprocess.run(["docker", "logs", name], capture_output=True, text=True, check=True)
    LOGS.extend((out.stdout + out.stderr).splitlines())


def restart(number, *more):
    """A new copy with the same number. Nothing of the one before is kept."""
    keep_logs(f"{NAME}-copy-{number}")
    docker("rm", "-f", f"{NAME}-copy-{number}")
    stack(f"start_copy {number} {' '.join(more)}")
    copy = Server(f"copy-{number}")
    assert copy.ready(), f"copy {number} is not ready"
    return copy


def tick(*copies):
    """Every copy does a pass of the timed work at the same moment. Without the lock that normally lets one do it, so
    this tests the steps themselves."""
    answers = at_once(*[lambda c=c: c.post("/v1/dev/tick", timeout=90) for c in copies])
    assert all(a.status == 200 for a in answers), answers
    return answers


def quiet(standin, *copies):
    """Sends everything that waits, then forgets it."""
    for _ in range(6):
        tick(*copies)
        if sql("SELECT (SELECT count(*) FROM outbox WHERE sent_at IS NULL)+(SELECT count(*) FROM deliveries WHERE status='pending')") == "0":
            break
    standin.reset()


def add_money(server, standin, user, cents=1000, status="captured"):
    """Starts adding money, and pays it at Razorpay. Nothing has told Payments about it yet."""
    started = server.post("/v1/topups", {"cents": cents, "country": "IN"}, token=user.token)
    assert started.status == 200, started
    return started.body["topup"]["id"], standin.pay(started.body["razorpay"]["order_id"], status)


def subscribe(server, user, name):
    """A live subscription, paid with exactly what was in the balance, so the balance is empty afterwards."""
    checkout = server.post("/v1/apps/shop/checkouts", {"name": name, "cents": PRICE, "kind": "subscription", "period": "month"}, proof="shop").body["checkout"]["id"]
    paid = server.post(f"/v1/checkouts/{checkout}/pay", token=user.token)
    assert paid.status == 200, paid
    return paid.body["subscription"]["id"]


def due(subs):
    """The period is over, and there is an approved card to fall back to. The server takes a charge from after the end
    of the period for the one of this renewal, so what this test charged a moment ago moves into the past."""
    sql(f"UPDATE topups SET created_at=created_at-86400 WHERE subscription_id IN ({','.join(repr(s) for s in subs)})")
    sql("UPDATE subscriptions SET period_end=extract(epoch FROM now())::bigint-5,rzp_customer_id='cust_test',rzp_token_id='token_'||id,mandate_currency='INR',mandate_max_minor=10000000 "
        f"WHERE id IN ({','.join(repr(s) for s in subs)})")


def auto_due(users):
    for user in users:
        sql("INSERT INTO auto_topups(balance_id,cents,currency,country,status,rzp_customer_id,rzp_token_id,max_minor,next_at,reminded_for,created_at,updated_at) "
            "SELECT id,2000,'INR','IN','active','cust_test','token_'||id,10000000,extract(epoch FROM now())::bigint-5,extract(epoch FROM now())::bigint-5,1,1 "
            f"FROM balances WHERE owner_id='{user.uuid}' AND mode='live' ON CONFLICT(balance_id) DO UPDATE SET next_at=excluded.next_at,reminded_for=excluded.reminded_for")


def asked_for(standin, what):
    """How often Razorpay was asked, for each subscription and for each balance's auto top-up."""
    topups = {t["id"]: t for t in rows("SELECT id,balance_id,subscription_id,purpose FROM topups")}
    asked = collections.Counter()
    for entry in standin.log(what):
        topup = topups.get(entry["notes"].get("topup_id"), {})
        asked[topup.get("subscription_id") or topup.get("balance_id") or "unknown"] += 1
    return asked


def subscriptions(subs):
    return rows(f"SELECT id,status,period_end-extract(epoch FROM now())::bigint AS left FROM subscriptions WHERE id IN ({','.join(repr(s) for s in subs)})")


# ------------------------------------------------------------------ starting

part("Starting")
stack("start_copy 1")
one = Server("copy-1")
assert one.ready(path="/healthz"), "copy 1 does not run"
early = one.get("/readyz")
check("A copy on a database without tables runs, but is not ready", early.status == 503 and early.code == "database_not_migrated", early.code)
changes = [json.loads(subprocess.run(["bash", "-c", f'. "{HERE}/stack.sh"; migrate 2>&1'], check=True, capture_output=True, text=True).stdout.splitlines()[-1])["changes"] for _ in "ab"]
check("migrate changes the database, and the second time nothing", changes[0] > 0 and changes[1] == 0, f"{changes[0]}, then {changes[1]}")
refused = [subprocess.run(["bash", "-c", f'. "{HERE}/stack.sh"; migrate "$(address {at})" 2>&1'], capture_output=True, text=True) for at in ("postgres wrong.pem", "other-name rds.pem")]
check("The database is refused when its certificate is signed by somebody else, and when it is for another name", all(r.returncode != 0 and "certificate" in r.stdout for r in refused), [r.stdout[-160:].strip() for r in refused])
if os.environ.get("UNDO_CLAIMS"):
    # can-it-fail.sh: whatever a copy claims is not claimed, and a charge it wrote down is not found again.
    sql("CREATE FUNCTION not_claimed() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.attempts=OLD.attempts THEN NEW.next_at=OLD.next_at; END IF; RETURN NEW; END $$;"
        "CREATE TRIGGER not_claimed BEFORE UPDATE ON deliveries FOR EACH ROW EXECUTE FUNCTION not_claimed();"
        "CREATE TRIGGER not_claimed BEFORE UPDATE ON outbox FOR EACH ROW EXECUTE FUNCTION not_claimed();"
        "CREATE FUNCTION not_found() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN NEW.charge_key=NEW.charge_key||random(); NEW.created_at=1; RETURN NEW; END $$;"
        "CREATE TRIGGER not_found BEFORE INSERT ON topups FOR EACH ROW WHEN (NEW.charge_key IS NOT NULL) EXECUTE FUNCTION not_found();")
stack("start_copy 2")
two = Server("copy-2")
check("Both copies are ready while Accounts and Razorpay don't answer at all", one.ready() and two.ready())
over_tls = sql("SELECT count(*) FILTER (WHERE ssl)||' of '||count(*) FROM pg_stat_ssl JOIN pg_stat_activity USING(pid) WHERE client_addr<>'127.0.0.1'")
check("Every connection to the database is over TLS", over_tls.split(" of ")[0] == over_tls.split(" of ")[1] != "0", over_tls)
stack("start_standin")
standin = StandIn()
assert standin.ready(path="/control/counts")
both = (one, two)
image = docker("image", "inspect", docker("inspect", "-f", "{{.Image}}", one.name), "-f", "{{.Size}} {{.Architecture}} {{.Config.User}}").split()
print(f"      Image: {int(image[0]) / 1e6:.1f} MB, {image[1]}, user {image[2]}")
check("The image does not run as administrator", image[2] not in ("", "0", "root"), image[2])
forgot = subprocess.run(["docker", "run", "--rm", "--network", NAME, "-e", "PAYMENTS_DATABASE_URL=postgres://x@127.0.0.1/x", "-e", "PAYMENTS_APP_SECRET=x",
    "-e", f"PAYMENTS_ENCRYPTION_KEY={'A' * 43}=", docker("inspect", "-f", "{{.Config.Image}}", one.name), "serve"], capture_output=True, text=True, timeout=60)
check("Without PAYMENTS_ENVIRONMENT it is production: it refuses to start without live keys", forgot.returncode != 0 and "production needs live Razorpay keys" in forgot.stdout + forgot.stderr, f"exit {forgot.returncode}")
time.sleep(1)
print("      Idle memory: " + ", ".join(docker("stats", "--no-stream", "--format", "{{.Name}} {{.MemUsage}}", one.name, two.name).replace(NAME + "-", "").splitlines()))

# ------------------------------------------------------------------ 1

part("1. What one copy saves, the other reads. The same for sign-in")
asha = one.sign_in("asha")
me = two.get("/v1/me", token=asha.token)
check("1 Signed in through copy 1, used at copy 2", me.status == 200 and me.body["account"]["uuid"] == asha.uuid, me.status)
product = one.post("/v1/apps/shop/products", {"name": "Credits", "cents": 500}, proof="shop").body["product"]["id"]
listed = two.get("/v1/apps/shop/products", proof="shop").body["items"]
check("1 Saved through copy 1, read at copy 2 at once", [p["id"] for p in listed] == [product], len(listed))

standin.reset()
for _ in range(3):
    sql(f"UPDATE sessions SET expires_at=0 WHERE owner='{asha.uuid}'")
    answers = at_once(*[lambda c=c: c.get("/v1/me", token=asha.token) for c in both * 6])
    if any(a.status != 200 for a in answers):
        break
kinds = collections.Counter(e["what"] for e in standin.log())
check("1 Both refresh the same expired sign-in at the same moment, 3 times: each refreshed once, still signed in",
      all(a.status == 200 for a in answers) and kinds["refresh"] == 3 and not kinds["family_ended"] and not kinds["refresh_conflict"], f"36 requests, {kinds['refresh']} refreshes, {kinds['family_ended']} sign-ins ended")

started = one.get("/v1/auth/start?return_to=/history")
state = urllib.parse.parse_qs(urllib.parse.urlsplit(started.headers["location"]).query)["state"][0]
cookie = started.headers["set-cookie"].split(";")[0]
standin.reset()
back = at_once(*[lambda c=c: c.get(f"/v1/auth/callback?state={state}&code=code-asha-{state[:6]}", headers={"cookie": cookie}) for c in both * 2])
sessions = [token for a in back for token in re.findall(r"sp_session=([^;]+)", " ".join(a.headers.get_all("set-cookie") or []))]
TOKENS.update([cookie.split("=")[1], *sessions])
check("1 A browser sign-in started at copy 1 and finished at both at once makes one session, and one answer has its cookie",
      [a.status for a in back] == [303] * 4 and len(sessions) == 1 and len(standin.log("exchange")) == 1, f"{[a.status for a in back]}, {len(sessions)} session, {len(standin.log('exchange'))} exchange")

docker("pause", f"{NAME}-standin")
slow = [c.get("/readyz").status for c in both]
docker("unpause", f"{NAME}-standin")
check("Accounts hangs: both copies stay ready", slow == [200, 200], slow)
with without_database():
    without = [(c.get("/healthz").status, c.get("/readyz").status) for c in both]
check("The database hangs: both run, and neither is ready", without == [(200, 503)] * 2, without)

part("2. Live connections: Payments has none, so this is left out")

# ------------------------------------------------------------------ 6

part("6. The same money is added once")
for copy in both:
    copy.ready()
standin.reset()
ROUNDS = 20
people = at_once(*[lambda i=i: both[i % 2].sign_in(f"payer{i}") for i in range(ROUNDS)])
slowest = 0


def pay_once(i, first):
    """Everything Razorpay and the browser can tell us about one payment, to both copies."""
    global slowest
    user, status = people[i], "captured" if i % 2 else "authorized"
    topup, payment = add_money(both[i % 2], standin, user, status=status)
    event = f"payment.{status}"
    captured, paid = f"evt_{uuid.uuid4().hex}", f"evt_{uuid.uuid4().hex}"
    done = {**payment, "status": "captured"}
    say = [lambda c=c: razorpay_says(c, event, payment, captured) for c in both]
    order = [lambda c=c: razorpay_says(c, "order.paid", done, paid) for c in both]
    browser = [lambda: confirm(both[i // 2 % 2], user, topup, payment), lambda: both[(i // 2 + 1) % 2].post(f"/v1/topups/{topup}/check", token=user.token)]
    answers = []
    if first == "captured":
        answers += at_once(*say, *browser)
        answers += at_once(say[0])
        answers += at_once(*order)
    elif first == "order.paid":
        # Razorpay does not promise the order of its messages.
        answers += at_once(*order)
        answers += at_once(*say, *browser)
    else:
        answers += at_once(*say, *order, *browser)
        answers += at_once(say[1], order[0])
    slowest = max([slowest] + [a.seconds for a in answers])
    return topup, payment["id"], answers


FIRST = ["captured", "captured", "order.paid", "order.paid", "everything at once"]
results = at_once(*[lambda i=i: pay_once(i, FIRST[i // 2 % 5]) for i in range(ROUNDS)])
answers = [a for _, _, given in results for a in given]
check("6 Every message and every confirmation was answered with 200", all(a.status == 200 for a in answers), f"{len(answers)} answers, {[a for a in answers if a.status != 200][:3]}")
state = rows("SELECT b.owner_id,b.cents,(SELECT count(*) FROM topups t WHERE t.balance_id=b.id AND t.status='paid') AS paid,"
             "(SELECT count(*) FROM history h WHERE h.balance_id=b.id) AS history,(SELECT COALESCE(sum(cents),0) FROM history h WHERE h.balance_id=b.id) AS history_cents,"
             "(SELECT count(*) FROM outbox o WHERE o.type LIKE '%moneyAdded' AND o.recipient=b.owner_id) AS tings,"
             "(SELECT count(*) FROM outbox o WHERE o.type LIKE '%moneyAdded' AND o.channel='email' AND o.data->>'topup_id'=(SELECT id FROM topups t WHERE t.balance_id=b.id)) AS emails "
             "FROM balances b WHERE b.mode='live'")
mine = [s for s in state if s["owner_id"] in {p.uuid for p in people}]
right = [s for s in mine if (s["cents"], s["paid"], s["history"], s["history_cents"], s["tings"], s["emails"]) == (1000, 1, 1, 1000, 1, 1)]
check(f"6 {ROUNDS} payments of 1000 cents, each told about 6 to 8 times: added exactly once, with one top-up, one line in the history, one ting and one email",
      len(right) == ROUNDS, f"{len(right)} of {ROUNDS} right, {sum(s['cents'] for s in mine)} cents in all, not right: {[s for s in mine if s not in right][:3]}")
captures = collections.Counter(e["payment"] for e in standin.log("capture") if e["done"])
check("6 Each authorized payment was captured once", len(captures) == ROUNDS // 2 and set(captures.values()) == {1}, f"{len(captures)} payments, {len(standin.log('capture'))} attempts")
print(f"      Slowest answer to a message or confirmation: {slowest:.2f} s (Razorpay wants one within 5 s)")
mallory = one.sign_in("mallory")
topup, payment = add_money(one, standin, mallory)
wrong = [razorpay_says(c, "payment.captured", payment, "evt_wrong", s) for c in both for s in ("0" * 64, "", "nonsense")]
left = sql(f"SELECT (SELECT status FROM topups WHERE id='{topup}')||' '||(SELECT cents FROM balances WHERE owner_id='{mallory.uuid}')||' '||(SELECT count(*) FROM rzp_events WHERE id='evt_wrong')")
check("6 A wrongly signed message is refused and adds nothing", {(a.status, a.code) for a in wrong} == {(400, "invalid_signature")} and left == "created 0 0", f"{len(wrong)} refused, then: {left}")

# ------------------------------------------------------------------ 3

part("3. Timed work happens once")
one.get("/v1/apps/shop/seller", proof="shop")
sql("UPDATE sellers SET status='approved',agreement_at=1 WHERE app_id='shop'")
hook = one.call("PUT", "/v1/apps/shop/webhook", {"url": "http://standin:9000/seller/hook", "mode": "live"}, proof="shop")
assert hook.status == 200, hook
rita, savers = one.sign_in("rita"), at_once(*[lambda i=i: two.sign_in(f"saver{i}") for i in range(6)])
SUBS = 8
topup, payment = add_money(one, standin, rita, PRICE * SUBS)
assert confirm(two, rita, topup, payment).body["paid"] is True
subs = [subscribe(both[i % 2], rita, f"Plan {i}") for i in range(SUBS)]
at_once(*[lambda s=s: s and one.get("/v1/balance", token=s.token) for s in savers])
quiet(standin, *both)

due(subs)
auto_due(savers)
events_before = int(sql("SELECT count(*) FROM deliveries"))
box_before = int(sql("SELECT count(*) FROM outbox"))
tick(*both)
for _ in range(4):
    tick(*both)
orders, charges = asked_for(standin, "order"), asked_for(standin, "charge")
check(f"3 {SUBS} due subscriptions with an empty balance and 6 due auto top-ups, both copies at once: one order and one charge for each",
      len(orders) == len(charges) == SUBS + 6 and set(orders.values()) == set(charges.values()) == {1}, f"{sum(orders.values())} orders and {sum(charges.values())} charges for {SUBS + 6}")
state = subscriptions(subs)
saved = rows(f"SELECT b.cents,(SELECT count(*) FROM history h WHERE h.balance_id=b.id) AS history FROM balances b WHERE owner_id IN ({','.join(repr(s.uuid) for s in savers)}) AND mode='live'")
check("3 Each renewed once, and each auto top-up added once", all(s["status"] == "active" and 27 * 86400 < s["left"] < 32 * 86400 for s in state) and [s["cents"] for s in saved] == [2000] * 6 and {s["history"] for s in saved} == {1}
      and sql(f"SELECT cents FROM balances WHERE owner_id='{rita.uuid}'") == "0", f"{len(state)} renewed, balances {[s['cents'] for s in saved]}")
sent = standin.log()
hooks = collections.Counter(e["event"] for e in sent if e["what"] == "webhook")
new_events = int(sql("SELECT count(*) FROM deliveries")) - events_before
check("3 Each webhook reached the seller once", len(hooks) == new_events >= SUBS and set(hooks.values()) == {1}, f"{sum(hooks.values())} sent for {new_events} events")
tings, emails = collections.Counter((e["key"], e["to"]) for e in sent if e["what"] == "ting"), len([e for e in sent if e["what"] == "email"])
new_tings, new_emails = (int(sql(f"SELECT count(*) FROM (SELECT channel FROM outbox ORDER BY id OFFSET {box_before}) x WHERE channel='{c}'")) for c in ("ting", "email"))
check("3 Each notification was sent once", len(tings) == new_tings > 0 and set(tings.values()) == {1} and emails == new_emails > 0, f"{sum(tings.values())} tings for {new_tings}, {emails} emails for {new_emails}")

# 300 at once, so that the copies really meet at the same rows.
sql("INSERT INTO deliveries(id,app_id,mode,event_id,type,body,next_at,created_at) SELECT 'dlv_many'||n,'shop','live','evt_many'||n,'ping','{}',1,extract(epoch FROM now())::bigint FROM generate_series(1,150) n")
sql("INSERT INTO outbox(event_key,channel,recipient,type,data,next_at,created_at) SELECT 'many'||n,CASE WHEN n%2=0 THEN 'ting' ELSE 'email' END,'many'||n,'silicon-payments.moneyAdded',jsonb_build_object('summary','many'||n),1,1 FROM generate_series(1,150) n")
standin.reset()
for _ in range(4):
    tick(*both, *both)
sent = standin.log()
hooks = collections.Counter(e["event"] for e in sent if e["what"] == "webhook")
told = collections.Counter(e["to"] for e in sent if e["what"] in ("ting", "email"))
check("3 150 webhooks and 150 notifications waiting, 4 passes at once: each sent once", len(hooks) == len(told) == 150 and set(hooks.values()) == set(told.values()) == {1}, f"{sum(hooks.values())} webhooks, {sum(told.values())} notifications")

yesterday = sql("SELECT to_char(now() AT TIME ZONE 'UTC'-interval '1 day','YYYY-MM-DD')")
sql(f"DELETE FROM reconciliations WHERE day='{yesterday}'; DELETE FROM leases WHERE name LIKE 'reconcile:%'")
standin.reset()
tick(*both)
tick(*both)
asked = [e["since"] for e in standin.log("reconcile")]  # one question for each day that a check looks at
check("3 The daily check with Razorpay was done once", len(asked) == len(set(asked)) > 0 and sql(f"SELECT count(*) FROM reconciliations WHERE day='{yesterday}'") == "1", f"{len(asked)} questions about {len(set(asked))} days")

# -------- Razorpay says it knows the receipt
sql("UPDATE auto_topups SET next_at=NULL,status='off'")
standin.set(refuse_receipts=True)
standin.reset()
due(subs[:2])
auto_due(savers[:1])
sql(f"UPDATE auto_topups SET status='active' WHERE balance_id=(SELECT id FROM balances WHERE owner_id='{savers[0].uuid}' AND mode='live')")
for _ in range(3):
    tick(*both)
state = subscriptions(subs[:2])
check("3 Razorpay refuses the receipt as used before: one order each, no charge, and nothing is past due",
      len(standin.log("order")) == 3 and not standin.log("charge") and all(s["status"] == "active" for s in state), f"{len(standin.log('order'))} orders, {len(standin.log('charge'))} charges, {[s['status'] for s in state]}")
standin.set(refuse_receipts=False)

# -------- a copy dies halfway through a charge
standin.set(charge_wait=6, charge_status="created")
quiet(standin, *both)
victim_sub = subs[2]
due([victim_sub])
by_address = {docker("inspect", "-f", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}", c.name): n for n, c in enumerate(both)}


def tick_quietly(copy):
    try:
        copy.post("/v1/dev/tick", timeout=60)
    except (OSError, http.client.HTTPException):
        pass


threading.Thread(target=tick_quietly, args=(one,), daemon=True).start()
until = time.monotonic() + 45
while not standin.log("charge") and time.monotonic() < until:
    time.sleep(0.1)
charge = standin.log("charge")[0]
dead = by_address[charge["caller"]]
docker("kill", both[dead].name)
alive = both[1 - dead]
standin.set(charge_wait=0)
for _ in range(3):
    tick(alive)
check(f"3 Copy {dead + 1} is killed while Razorpay is charging: the other copy does not charge again", len(standin.log("charge")) == 1 and len(standin.log("order")) == 1 and subscriptions([victim_sub])[0]["status"] == "active",
      f"{len(standin.log('order'))} order, {len(standin.log('charge'))} charge")
standin.post("/control/payment", {"id": charge["payment"], "status": "captured"})
sql(f"UPDATE topups SET created_at=created_at-300 WHERE subscription_id='{victim_sub}' AND status='created'")
both = tuple(restart(n + 1) if n == dead else c for n, c in enumerate(both))
one, two = both
tick(*both)
tick(*both)
after = subscriptions([victim_sub])[0]
topups = rows(f"SELECT status,rzp_payment_id FROM topups WHERE subscription_id='{victim_sub}' AND rzp_payment_id='{charge['payment']}'")
check("3 When Razorpay shows the money, it is added once and pays the renewal", len(topups) == 1 and topups[0]["status"] == "paid" and after["left"] > 27 * 86400 and len(standin.log("charge")) == 1
      and sql(f"SELECT cents FROM balances WHERE owner_id='{rita.uuid}'") == "0", f"{len(topups)} top-up, renewed for {after['left'] // 86400} days, {len(standin.log('charge'))} charge")
standin.set(charge_status="captured")

# ------------------------------------------------------------------ 4

part("4. SIGTERM in the middle of requests")
shoppers = at_once(*[lambda i=i: both[i % 2].sign_in(f"shopper{i}") for i in range(12)])
quiet(standin, *both)
standin.set(delay_ms=60)
serving = {one.name: True, two.name: True}
stop_all = threading.Event()
sent, failures, replies = [], [], collections.Counter()
lock = threading.Lock()


def balancer():
    """As a load balancer does it: asks /readyz again and again, and sends nothing new to a copy that says no."""
    while not stop_all.is_set():
        for copy in both:
            try:
                serving[copy.name] = copy.get("/readyz", timeout=2).status == 200
            except (OSError, http.client.HTTPException):
                serving[copy.name] = False
        time.sleep(0.25)


def shop(n, user):
    connections, turn = {}, itertools.count(n)
    while not stop_all.is_set():
        ready = [c for c in both if serving[c.name]]
        copy = ready[next(turn) % len(ready)]
        connection = connections.setdefault(copy.name, copy.connect())
        key, money = str(uuid.uuid4()), next(turn) % 3 != 0
        try:
            answer = (copy.post("/v1/topups", {"cents": 100, "country": "US", "mode": "test"}, token=user.token, key=key, connection=connection) if money
                      else copy.get("/v1/balance?mode=test", token=user.token, connection=connection))
            ok = answer.status == 200
        except (OSError, http.client.HTTPException) as error:
            answer, ok = repr(error), False
        with lock:
            replies[copy.name] += 1
            if not ok:
                failures.append((copy.name, answer))
            elif money:
                sent.append((user, key))


# A renewal whose charge takes 4 seconds is running in copy 1 when it is told to stop.
standin.set(charge_wait=4)
slow_sub = subs[3]
due([slow_sub])
threads = [threading.Thread(target=shop, args=(n, u), daemon=True) for n, u in enumerate(shoppers)] + [threading.Thread(target=balancer, daemon=True)]
for t in threads:
    t.start()
pass_done = []
threading.Thread(target=lambda: pass_done.append(one.post("/v1/dev/tick", timeout=60)), daemon=True).start()
until = time.monotonic() + 40
while not standin.log("charge") and time.monotonic() < until:
    time.sleep(0.05)
told_to_stop = time.monotonic()
before_stop = replies.copy()
docker("kill", "--signal", "TERM", one.name)
time.sleep(0.3)
stopping = one.get("/readyz")
code = int(docker("wait", one.name))
took = time.monotonic() - told_to_stop
after_exit = replies.copy()
time.sleep(2)
stop_all.set()
for t in threads:
    t.join(45)
check("4 After SIGTERM copy 1 says it is not ready, and still answers", stopping.status == 503 and stopping.code == "stopping", stopping.code)
check("4 Copy 1 exits with 0 within 25 seconds", code == 0 and took < 25, f"exit {code} after {took:.1f} s")
check("4 No request failed", not failures and sum(replies.values()) > 100, f"{sum(replies.values())} requests, {len(failures)} failed {failures[:3]}")
check("4 Copy 1 answered requests while it was stopping, and copy 2 carried on", after_exit[one.name] > before_stop[one.name] and replies[two.name] > after_exit[two.name],
      f"copy 1: {after_exit[one.name] - before_stop[one.name]} after SIGTERM, copy 2: {replies[two.name] - after_exit[two.name]} after copy 1 was gone")
in_database = {r["owner_id"]: r for r in rows("SELECT b.owner_id,b.cents,(SELECT count(*) FROM topups t WHERE t.balance_id=b.id) AS topups FROM balances b WHERE b.mode='test'")}
told = collections.Counter(u.uuid for u, _ in sent)
check("4 Every change was made once: none lost, none twice", all(in_database[u]["cents"] == n * 100 and in_database[u]["topups"] == n for u, n in told.items()) and len(told) == 12, f"{len(sent)} answered, {sum(r['topups'] for r in in_database.values())} in the database")
again = at_once(*[lambda u=u, k=k: two.post("/v1/topups", {"cents": 100, "country": "US", "mode": "test"}, token=u.token, key=k) for u, k in sent[::max(1, len(sent) // 20)]])
count = sql("SELECT count(*) FROM topups WHERE mode='test'")
check("4 The same Idempotency-Key at copy 2 gets the first answer again", all(a.status == 200 and a.headers["idempotent-replayed"] == "true" for a in again) and int(count) == len(sent), f"{len(again)} repeated, {count} in the database")
check("4 The charge that was running when copy 1 was told to stop was finished, once", len(standin.log("charge")) == 1 and subscriptions([slow_sub])[0]["left"] > 27 * 86400 and [a.status for a in pass_done] == [200],
      f"{len(standin.log('charge'))} charge, renewed for {subscriptions([slow_sub])[0]['left'] // 86400} days")
standin.set(delay_ms=0, charge_wait=0)

# ------------------------------------------------------------------ 5

part("5. Both start again with nothing kept")
quiet(standin, two)
WHOLE = ("SELECT (SELECT count(*)||' '||sum(cents) FROM balances)||' '||(SELECT count(*) FROM topups)||' '||(SELECT count(*) FROM payments)||' '||(SELECT count(*)||' '||sum(cents) FROM history)"
         "||' '||(SELECT count(*) FROM subscriptions WHERE status='active')||' '||(SELECT count(*) FROM products)")
before = sql(WHOLE)
docker("stop", "-t", "30", two.name)
both = one, two = restart(1), restart(2)
answers = at_once(*[lambda c=c: c.get("/v1/balance", token=people[0].token) for c in both])
check("5 Everyone is still signed in, and every number is the same", all(a.status == 200 and a.body["spendable_cents"] == 1000 for a in answers) and sql(WHOLE) == before, before)
off = sql("SELECT (SELECT COALESCE(sum(cents),0) FROM topups WHERE status='paid')-(SELECT COALESCE(sum(cents),0) FROM balances)-(SELECT COALESCE(sum(cents-refunded_cents),0) FROM payments)")
check("The books add up: all money added is in a balance or was spent", off == "0", f"off by {off} cents")

part("Logs")
for copy in both:
    keep_logs(copy.name)
check_log_lines(LOGS)
print(f"\nThe checks took {time.monotonic() - STARTED:.0f} s.")
finish()
