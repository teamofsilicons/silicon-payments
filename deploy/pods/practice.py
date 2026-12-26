"""The checks of practice.sh: a server on a copy of the real data, started as deploy/pods/README.md says. It is only in a
network without a way out, where every live name leads to the stand-in, so whatever it tries is seen and nothing is reached."""
import collections
import json
import subprocess
import time

from pods import HERE, NAME, Server, StandIn, check, check_logs, confirm, docker, dump, finish, inside, sql, stack

INTERVAL = 30  # seconds between two passes of the timed work (crates/server/src/worker.rs)

one, standin = Server("copy-1"), StandIn()
assert one.ready() and standin.ready(path="/control/counts")

# ------------------------------------------------------------------ everything a pass of the timed work would act on
rita = one.sign_in("rita")
started = one.post("/v1/topups", {"cents": 700, "country": "IN"}, token=rita.token).body
assert confirm(one, rita, started["topup"]["id"], standin.pay(started["razorpay"]["order_id"], "captured")).body["paid"] is True
one.get("/v1/apps/shop/seller", proof="shop")
sql("UPDATE sellers SET status='approved',agreement_at=1 WHERE app_id='shop'")
assert one.call("PUT", "/v1/apps/shop/webhook", {"url": "http://standin:9000/seller/hook"}, proof="shop").status == 200
bought, forgotten = (one.post("/v1/apps/shop/checkouts", {"name": "Pro", "cents": 700, "kind": "subscription", "period": "month"}, proof="shop").body["checkout"]["id"] for _ in "ab")
assert one.post(f"/v1/checkouts/{bought}/pay", token=rita.token).status == 200
one.get("/auth/start")
NOW = "extract(epoch FROM now())::bigint"
sql(f"UPDATE subscriptions SET period_end={NOW}-5,rzp_customer_id='cust_x',rzp_token_id='token_x',mandate_currency='INR',mandate_max_minor=10000000;"
    f"INSERT INTO auto_topups(balance_id,cents,currency,country,status,rzp_customer_id,rzp_token_id,max_minor,next_at,created_at,updated_at) SELECT id,2000,'INR','IN','active','cust_x','token_x',10000000,{NOW}-5,1,1 FROM balances WHERE mode='live';"
    f"UPDATE checkouts SET expires_at=1 WHERE id='{forgotten}'; UPDATE oauth_flows SET created_at=1")
waiting = sql("SELECT (SELECT count(*) FROM deliveries WHERE status='pending')||' webhooks, '||(SELECT count(*) FROM outbox WHERE sent_at IS NULL AND channel='ting')||' tings, '||(SELECT count(*) FROM outbox WHERE sent_at IS NULL AND channel='email')||' emails'")
check("Before: a due renewal, a due auto top-up, and webhooks and notifications that wait", all(not part.startswith("0") for part in waiting.split(", ")), waiting)
docker("rm", "-f", one.name)

print("\n--- The practice copy")
standin.reset()
before = dump()
stack("start_practice practice")
began = time.monotonic()
answers = inside(("practice", "GET", "/readyz", 30), ("practice", "GET", "/healthz", 0), ("practice", "GET", "/v1/balance", 0), ("practice", "GET", "/v1/apps/shop/products", 0),
                 ("practice", "POST", "/v1/dev/tick", 0), ("practice", "POST", "/v1/dev/clock", 0), ("practice", "GET", "/v1/dev/outbox", 0))
check("With made-up Razorpay values it starts and serves, and /v1/dev/* does not exist", [a[0] for a in answers] == [200, 200, 401, 401, 404, 404, 404], [a[0] for a in answers])
logs = docker("logs", f"{NAME}-practice").splitlines()
check("Its log says in one line that the timer is off", sum("PAYMENTS_TIMER is off" in line for line in logs) == 1)
time.sleep(max(0, 2 * INTERVAL + 5 - (time.monotonic() - began)))
after = dump()
check(f"{time.monotonic() - began:.0f} seconds later, more than two passes, nothing in the database has changed", after == before, f"{len(before.splitlines())} lines compared")
check("It called nobody", not standin.log() and not standin.counts(), standin.log()[:3])

print("\n--- The same copy with the timer on, to see that this test would notice")
stack("start_practice awake -e PAYMENTS_TIMER=on")
until = time.monotonic() + INTERVAL + 15
while time.monotonic() < until and not ({"https", "webhook"} <= {e["what"] for e in standin.log()} and any(e.get("host") == "api.razorpay.com" for e in standin.log())):
    time.sleep(0.5)
tried = collections.Counter(e.get("host") or e["what"] for e in standin.log())
check("It starts at once: a webhook to the seller, and calls to Razorpay", tried["webhook"] > 0 and tried["api.razorpay.com"] > 0 and dump() != before, dict(tried))
docker("rm", "-f", f"{NAME}-awake")

print("\n--- What must not start")


def refuses(environment, **settings):
    """Starts one that should give up at once: whether it did, and what it said."""
    options = [o for k, v in {"PAYMENTS_ENVIRONMENT": environment, "PAYMENTS_DATABASE_URL": "postgres://nobody@127.0.0.1/none", "PAYMENTS_APP_SECRET": "x", "PAYMENTS_ENCRYPTION_KEY": "A" * 43 + "=",
               "RAZORPAY_KEY_ID": "practice", "PAYMENTS_TIMER": "off", **settings}.items() for o in ("-e", f"{k}={v}")]
    ended = subprocess.run(["bash", "-c", f'. "{HERE}/stack.sh"; docker run --rm --network "$NAME-closed" "$@" "$IMAGE" serve', "-", *options], capture_output=True, text=True, timeout=60)
    return ended.returncode, ended.stdout


live = [refuses(e, RAZORPAY_KEY_ID="rzp_live_madeup") for e in ("staging", "development")]
check("Outside production a live Razorpay key is refused", all(code == 1 and "production only" in said for code, said in live), [code for code, _ in live])
practice_keys, typo = refuses("production"), refuses("staging", PAYMENTS_TIMER="of")
check("In production made-up keys are refused, and a timer setting that is neither on nor off anywhere", practice_keys[0] == typo[0] == 1 and "live Razorpay keys" in practice_keys[1] and "PAYMENTS_TIMER must be" in typo[1], [practice_keys[0], typo[0]])

check_logs([f"{NAME}-practice"])
finish()
