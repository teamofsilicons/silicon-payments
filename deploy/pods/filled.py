"""Importing this fills the database through copy 1, as customers and a seller do: money, a sale, a subscription, bank
details, a payout, webhooks, sign-ins, saved answers. For practice.py and old_data.py. What it made is in its names."""
import hashlib
import urllib.parse

from pods import Server, StandIn, confirm, sql

one, standin = Server("copy-1"), StandIn()
assert one.ready() and standin.ready(path="/control/counts")

# ------------------------------------------------------------------ everything a pass of the timed work would act on
rita = one.sign_in("rita")
TOPUP, SAVED = {"cents": 10_700, "country": "IN"}, {}  # SAVED: answers kept for an Idempotency-Key
SAVED["topup"] = one.post("/v1/topups", TOPUP, token=rita.token, key="practice-topup")
started = SAVED["topup"].body
assert confirm(one, rita, started["topup"]["id"], standin.pay(started["razorpay"]["order_id"], "captured")).body["paid"] is True
one.get("/v1/apps/shop/seller", proof="shop")
sql("UPDATE sellers SET status='approved',agreement_at=1 WHERE app_id='shop'")
SECRET = one.call("PUT", "/v1/apps/shop/webhook", {"url": "http://standin:9000/seller/hook"}, proof="shop").body["secret"]
assert one.call("PUT", "/v1/apps/rival/webhook", {"url": "http://standin:9000/seller/hook"}, proof="rival").status == 200
big = one.post("/v1/apps/shop/checkouts", {"name": "Setup", "cents": 10_000}, proof="shop").body["checkout"]["id"]
assert one.post(f"/v1/checkouts/{big}/pay", token=rita.token).status == 200
DETAILS = {"legal_name": "Shop LLP", "country": "IN", "bank": {"account_number": "000111222333", "ifsc": "TEST0000001"}, "tax": {"pan": "ABCDE1234F"}}
SAVED["details"] = one.call("PUT", "/v1/apps/shop/payout-details", DETAILS, proof="shop", key="practice-details")
sql("SET session_replication_role=replica; UPDATE earnings SET available_at=1")
assert one.post("/v1/apps/shop/payouts", proof="shop").status == 200
bought, forgotten = (one.post("/v1/apps/shop/checkouts", {"name": "Pro", "cents": 700, "kind": "subscription", "period": "month"}, proof="shop").body["checkout"]["id"] for _ in "ab")
assert one.post(f"/v1/checkouts/{bought}/pay", token=rita.token).status == 200
one.get("/v1/auth/start")
NOW = "extract(epoch FROM now())::bigint"
sql(f"UPDATE subscriptions SET period_end={NOW}-5,rzp_customer_id='cust_x',rzp_token_id='token_x',mandate_currency='INR',mandate_max_minor=10000000;"
    f"INSERT INTO auto_topups(balance_id,cents,currency,country,status,rzp_customer_id,rzp_token_id,max_minor,next_at,created_at,updated_at) SELECT id,2000,'INR','IN','active','cust_x','token_x',10000000,{NOW}-5,1,1 FROM balances WHERE mode='live';"
    f"UPDATE checkouts SET expires_at=1 WHERE id='{forgotten}'; UPDATE oauth_flows SET created_at=1")
flow = one.get("/v1/auth/start")
state, cookie = urllib.parse.parse_qs(urllib.parse.urlsplit(flow.headers["location"]).query)["state"][0], flow.headers["set-cookie"].split(";")[0]
CALLBACK = f"/v1/auth/callback?state={state}&code=code-rita-{state[:8]}"
old, leaving = one.sign_in("rita"), one.sign_in("rita")
sql(f"UPDATE sessions SET expires_at=1 WHERE hash='{hashlib.sha256(old.token.encode()).hexdigest()}'")
