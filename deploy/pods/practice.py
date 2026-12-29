"""The checks of practice.sh: a server on a copy of the real data, started as deploy/pods/README.md says. It is only in a
network without a way out, where every live name leads to the stand-in, so whatever it tries is seen and nothing is reached."""
import collections
import json
import subprocess
import time

from filled import CALLBACK, DETAILS, SAVED, TOPUP, cookie, leaving, old, one, rita, standin, state
from pods import HERE, NAME, Server, check, check_log_lines, docker, dump, finish, inside, sql, stack

INTERVAL = 30  # seconds between two passes of the timed work (crates/server/src/worker.rs)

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


# ------------------------------------------------------------------ what is sealed in the database, and a key that can't open it
print("\n--- A made-up encryption key and app secret")


def sealed():
    """A checksum of every sealed value: {"table.column": {row: checksum}}."""
    return {f"{table}.{column}": dict(line.rsplit("=", 1) for line in sql(f"SELECT {row}||'='||md5({column}) FROM {table} WHERE {column} IS NOT NULL").splitlines())
            for table, row, column in (("sessions", "hash", "tokens"), ("oauth_flows", "state_hash", "verifier"), ("oauth_flows", "state_hash", "session_token"), ("operations", "scope||'/'||key", "response"),
                                       ("sellers", "app_id", "payout_details"), ("payouts", "id", "details"), ("webhooks", "app_id||'/'||mode", "secret"))}


kept = sealed()
check("Before: something is saved in every sealed column", all(kept.values()), {k: len(v) for k, v in kept.items()})
CLOSED = "sealed_with_another_key"


def clean(answers, slowest):
    """answers: {what: (status, code, wanted code or None for a 200)}."""
    wrong = {k: v for k, v in answers.items() if v[1] != v[2] or (v[2] is None and v[0] != 200)}
    return not wrong and slowest < 15, wrong or f"{len(answers)} calls, slowest {slowest:.1f} s"


# The practice copy as it will really be: Accounts can't be reached, so only what comes before that can be asked.
asks = {"a saved sign-in": ("GET", "/v1/balance", {"authorization": f"Bearer {rita.token}"}, "", "session_expired"),
        "one that has to be refreshed": ("GET", "/v1/balance", {"authorization": f"Bearer {old.token}"}, "", "session_expired"),
        "the same Idempotency-Key again": ("POST", "/v1/topups", {"authorization": f"Bearer {rita.token}", "idempotency-key": "practice-topup"}, json.dumps(TOPUP), "session_expired"),
        "the end of a browser sign-in": ("GET", CALLBACK, {"cookie": cookie}, "", CLOSED)}
# In real data every sign-in was made by the Accounts this copy is pointed at, so it finds them. Here the stand-in made them.
sql("UPDATE sessions SET accounts='https://backend.accounts.teamofsilicons.com'")
began, answers = time.monotonic(), inside(*[("practice", m, path, 0, headers, body) for m, path, headers, body, _ in asks.values()])
sql("UPDATE sessions SET accounts='http://standin:9000'")
check("The practice copy says cleanly that it can't open them", *clean({k: (status, json.loads(body or "{}").get("error", {}).get("code"), asks[k][4]) for k, (status, body) in zip(asks, answers)}, (time.monotonic() - began) / len(asks)))

# A copy with the same made-up values, but where a new sign-in works, so every route behind one is reached too.
stack('start_copy 2 -e PAYMENTS_TIMER=off -e PAYMENTS_ENCRYPTION_KEY="$MADE_UP_KEY" -e PAYMENTS_APP_SECRET=practice -e RAZORPAY_KEY_ID=practice -e RAZORPAY_KEY_SECRET=practice -e RAZORPAY_WEBHOOK_SECRET=practice')
two = Server("copy-2")
check("It gets ready", two.ready())
admin, shop = {"token": two.sign_in("admin").token}, {"proof": "shop"}
asks = {"saved sign-in": ("GET", "/v1/balance", None, {"token": rita.token}, "session_expired"), "saved sign-in, a change": ("POST", "/v1/topups", TOPUP, {"token": rita.token}, "session_expired"),
        "sign-in to refresh": ("GET", "/v1/me", None, {"token": old.token}, "session_expired"),
        "browser sign-in": ("GET", CALLBACK, None, {"headers": {"cookie": cookie}}, CLOSED), "browser sign-in, cancelled": ("GET", f"/v1/auth/callback?state={state}&error=access_denied", None, {"headers": {"cookie": cookie}}, CLOSED),
        "same key again, a person": ("POST", "/v1/topups", TOPUP, {"token": two.sign_in("rita").token, "key": "practice-topup"}, CLOSED), "same key again, an app": ("PUT", "/v1/apps/shop/payout-details", DETAILS, {**shop, "key": "practice-details"}, CLOSED),
        "read bank details": ("GET", "/v1/apps/shop/payout-details", None, shop, CLOSED), "change bank details": ("PUT", "/v1/apps/shop/payout-details", DETAILS, shop, CLOSED),
        "ask for a payout": ("POST", "/v1/apps/shop/payouts", {}, shop, CLOSED), "ask with new bank details": ("POST", "/v1/apps/shop/payouts", DETAILS, shop, CLOSED),
        "payouts as an admin sees them": ("GET", "/v1/admin/list/payouts", None, admin, CLOSED), "payouts as the seller sees them": ("GET", "/v1/apps/shop/payouts", None, shop, None),
        "new webhook secret": ("PUT", "/v1/apps/shop/webhook", {"url": "http://standin:9000/seller/hook", "rotate": True}, shop, CLOSED), "same webhook address": ("PUT", "/v1/apps/shop/webhook", {"url": "http://standin:9000/seller/hook"}, shop, None),
        "read the webhook": ("GET", "/v1/apps/shop/webhook", None, shop, None), "remove one's own webhook": ("DELETE", "/v1/apps/rival/webhook", None, {"proof": "rival"}, None),
        "sign out": ("POST", "/v1/auth/logout", {}, {"token": leaving.token}, None)}
answers = {k: (two.call(m, path, body, **who), wanted) for k, (m, path, body, who, wanted) in asks.items()}
check("Every route that needs a sealed value says so cleanly, and nothing hangs", *clean({k: (a.status, a.code, wanted) for k, (a, wanted) in answers.items()}, max(a.seconds for a, _ in answers.values())))
now = sealed()
gone = {k: [row for row, sum in v.items() if now[k].get(row) != sum] for k, v in kept.items()}
check("Every sealed value is the same as before. Only the webhook its seller removed is gone", gone.pop("webhooks.secret") == ["rival/test"] and not any(gone.values()), {k: v for k, v in gone.items() if v} or f"{sum(map(len, kept.values()))} values")
practice_log = docker("logs", f"{NAME}-practice").splitlines()
docker("rm", "-f", f"{NAME}-practice")

print("\n--- The right key again")
stack("start_copy 1 -e PAYMENTS_TIMER=off")
one = Server("copy-1")
assert one.ready()
again = {"topup": one.post("/v1/topups", TOPUP, token=rita.token, key="practice-topup"), "details": one.call("PUT", "/v1/apps/shop/payout-details", DETAILS, proof="shop", key="practice-details")}
check("The same Idempotency-Key gives the first answer again", all(a.headers.get("idempotent-replayed") == "true" and a.body == SAVED[k].body for k, a in again.items()))
listed = one.get("/v1/admin/list/payouts", token=one.sign_in("admin").token).body["items"][0]["details"]
check("Both sign-ins work, the browser finishes its own, and bank details and the payout's can be read",
      [one.get("/v1/balance", token=u.token).status for u in (rita, old)] == [200, 200] and one.get(CALLBACK, headers={"cookie": cookie}).status == 303
      and one.get("/v1/apps/shop/payout-details", proof="shop").body["details"]["legal_name"] == "Shop LLP" and listed == DETAILS)
docker("rm", "-f", one.name)

print("\n--- The same copy with the timer on, to see that this test would notice")
standin.reset()
before = dump()
stack('start_practice awake -e PAYMENTS_TIMER=on -e PAYMENTS_ENCRYPTION_KEY="$TEST_ENCRYPTION_KEY"')
until = time.monotonic() + INTERVAL + 15
while time.monotonic() < until and not ({"https", "webhook"} <= {e["what"] for e in standin.log()} and any(e.get("host") == "api.razorpay.com" for e in standin.log())):
    time.sleep(0.5)
tried = collections.Counter(e.get("host") or e["what"] for e in standin.log())
check("It starts at once: a webhook to the seller, and calls to Razorpay", tried["webhook"] > 0 and tried["api.razorpay.com"] > 0 and dump() != before, dict(tried))
docker("rm", "-f", f"{NAME}-awake")
sql("UPDATE deliveries SET status='pending',attempts=0,next_at=1")
standin.reset()
two.post("/v1/dev/tick")
left = sql("SELECT count(*) FILTER (WHERE status='pending' AND attempts=0)||' of '||count(*) FROM deliveries")
check("With a made-up key a webhook isn't sent with a wrong signature. It waits", not standin.log("webhook") and len(set(left.split(" of "))) == 1, left)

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

check_log_lines(practice_log + docker("logs", two.name).splitlines(), allowed=("A saved value can't be opened",))
finish()
