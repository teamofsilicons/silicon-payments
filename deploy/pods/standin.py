#!/usr/bin/env python3
"""Stands in for every service Silicon Payments asks, for the tests in this folder. Everything is kept in memory.

    python3 standin.py --port 9000 --delay-ms 0 --https-port 443

It answers for Silicon Accounts, Organizations, Apps and Ting, for Razorpay (/rzp), exchange rates (/fx), Postmark
(/email) and a seller's own server (/seller/hook). It never passes a call on, and no key of anybody works here.
On --https-port it only writes down who was called, and hangs up: where the live names lead here, no call goes unseen.

Anybody can sign in: 'slt-asha-1' and 'code-asha-1' sign in the Carbon c:asha, 'slt-si.nova-1' her Silicon si:nova, and
'slt-si.kit.bela-1' the Silicon si:kit of c:bela. Accounts are known once they have signed in.

  GET  /control/counts     how often each address was called
  POST /control/reset      starts counting, and the log, from zero
  GET  /control/log        orders, charges, captures, refreshes, tings, emails and webhooks, in order
  POST /control/set        {"delay_ms": 50, "charge_wait": 8, "charge_status": "created", "refuse_receipts": true,
                            "orgs": {"olga": {"org_id": "org_1", "name": "Acme", "admin": true}}, "authors": {"shop": ["arun"]},
                            "hook_fails": 2, "refund_status": "refused", "refunds_left": 1, "refund_wait": 1,
                            "check_wait": 3, "clock": 86400}: a slow answer to the daily check, and payments made a day from now.
                           {"accounts": "down"}: Silicon Accounts answers nothing about tokens. {"feed": "down"}: it doesn't
                           push sign-outs
  POST /control/pay        {"order_id", "status"}: somebody pays an order at Razorpay's checkout
  POST /control/payment    {"id", "status"}: what Razorpay shows for a payment from now on
  POST /control/sign-out   {"name": "asha"}: every sign-in of this account ends at Silicon Accounts
"""
import argparse
import base64
import collections
import datetime
import hashlib
import json
import queue
import re
import secrets
import socket
import threading
import time
import urllib.parse
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LOCK = threading.RLock()
COUNTS, LOG = collections.Counter(), []
SETTINGS = {"delay_ms": 0, "charge_wait": 0, "charge_status": "captured", "refuse_receipts": False,
            "orgs": {}, "authors": {}, "hook_fails": 0, "refund_status": "processed", "refunds_left": None, "refund_wait": 0, "check_wait": 0, "clock": 0, "accounts": "up", "feed": "up"}
APPS = {"shop": "Shop", "rival": "Rival", "silicon-payments": "Silicon Payments"}
ACCOUNTS, ACCESS, REFRESH, ANSWERS = {}, {}, {}, {}
ORDERS, PAYMENTS, REFUNDS = {}, {}, []
ROUTES = []


class Refused(Exception):
    def __init__(self, status, body):
        self.status, self.body = status, body


def route(method, path):
    pattern = re.compile("^" + re.sub(r"\{\w+\}", "([^/]+)", path) + "$")
    return lambda handler: ROUTES.append((method, path, pattern, handler)) or handler


def log(what, **fields):
    with LOCK:
        LOG.append({"what": what, "at": time.time(), **fields})


def stamp(seconds):
    return (datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(seconds=seconds)).strftime("%Y-%m-%dT%H:%M:%S.000Z")


# ---- Silicon Accounts

class Key:
    """Signs access tokens with Ed25519 (RFC 8032), which Python doesn't bring along. For made-up tokens only."""
    P, L = 2**255 - 19, 2**252 + 27742317777372353535851937790883648493
    D = -121665 * pow(121666, -1, P) % P
    Y = 4 * pow(5, -1, P) % P
    X = 15112221349535400772501151409588531511454012693041857206046113283949847762202

    def __init__(self):
        seed = hashlib.sha512(secrets.token_bytes(32)).digest()
        self.a, self.prefix = int.from_bytes(seed[:32], "little") & ((1 << 254) - 8) | (1 << 254), seed[32:]
        self.public = self.times(self.a)

    def times(self, n):
        """n times the base point, as 32 bytes."""
        P, D = self.P, self.D
        def add(p, q):
            a, b, c, d = (p[1] - p[0]) * (q[1] - q[0]) % P, (p[1] + p[0]) * (q[1] + q[0]) % P, 2 * p[3] * q[3] * D % P, 2 * p[2] * q[2] % P
            e, f, g, h = b - a, d - c, d + c, b + a
            return e * f % P, g * h % P, f * g % P, e * h % P
        sum_, point = (0, 1, 1, 0), (self.X, self.Y, 1, self.X * self.Y % P)
        while n:
            if n & 1:
                sum_ = add(sum_, point)
            point, n = add(point, point), n >> 1
        z = pow(sum_[2], -1, P)
        return (sum_[1] * z % P | (sum_[0] * z % P & 1) << 255).to_bytes(32, "little")

    def sign(self, text):
        number = lambda *parts: int.from_bytes(hashlib.sha512(b"".join(parts)).digest(), "little") % self.L
        r = number(self.prefix, text)
        point = self.times(r)
        return point + ((r + number(point, self.public, text) * self.a) % self.L).to_bytes(32, "little")


def b64(raw):
    return base64.urlsafe_b64encode(raw).rstrip(b"=")


KEY, ISSUER = Key(), "https://accounts.example"

def account(name):
    """'asha' is a Carbon, 'si.nova' a Silicon of c:asha, 'si.kit.bela' a Silicon of c:bela."""
    with LOCK:
        if name not in ACCOUNTS:
            silicon = name.startswith("si.")
            short, _, custodian = name[3:].partition(".") if silicon else (name, "", "")
            custodian = custodian or "asha"
            ACCOUNTS[name] = {"uuid": str(uuid.uuid5(uuid.NAMESPACE_DNS, name + ".example")), "kind": "silicon" if silicon else "carbon",
                "id": ("si:" if silicon else "c:") + short, "display_name": short.title(), "pfp_url": f"https://photos.example/{short}.png", "status": "active",
                **({"custodian": {"uuid": account(custodian)["uuid"], "id": "c:" + custodian}} if silicon else {"email": f"{short}@example.test"})}
        return ACCOUNTS[name]


def signed_in(name, family):
    who, now = account(name), int(time.time())
    claims = {"iss": ISSUER, "aud": "silicon-payments", "sub": who["uuid"], "exp": now + 1800, "iat": now, "nbf": now, "jti": secrets.token_hex(12), "kind": who["kind"],
              "id": who["id"], "mid": f"silicon-payments:{who['uuid']}", "fid": family, "scope": "profile email timezone"}
    text = b".".join(b64(json.dumps(part).encode()) for part in ({"alg": "EdDSA", "typ": "JWT", "kid": "standin"}, claims))
    access, refresh = (text + b"." + b64(KEY.sign(text))).decode(), "refresh-" + secrets.token_hex(12)
    with LOCK:
        ACCESS[access] = REFRESH[refresh] = {"name": name, "family": family, "used": False, "exp": claims["exp"]}
    return {"access_token": access, "token_type": "Bearer", "expires_in": 1800, "access_token_expires_at": stamp(1800), "refresh_token": refresh}


FAMILIES_ENDED, USED = set(), set()
SIGN_OUTS, LISTENING = [], set()


def end(family, name):
    """The sign-in ends, and whoever listens for sign-outs hears of it."""
    with LOCK:
        FAMILIES_ENDED.add(family)
        SIGN_OUTS.append(account(name)["uuid"])
        for listener in LISTENING:
            listener.put(len(SIGN_OUTS))


def there():
    if SETTINGS["accounts"] == "down":
        raise Refused(503, {"error": {"code": "unavailable", "message": "Silicon Accounts is down."}})


@route("GET", "/.well-known/jwks.json")
def jwks(call):
    there()
    return {"keys": [{"kty": "OKP", "crv": "Ed25519", "alg": "EdDSA", "use": "sig", "kid": "standin", "x": b64(KEY.public).decode()}]}


@route("GET", "/v1/events/stream")
def sign_outs(call):
    """Pushes sign-outs until the feed goes down. A receiver starts with what happens next."""
    say = queue.SimpleQueue()
    with LOCK:
        if SETTINGS["feed"] == "down":
            raise Refused(503, {"error": {"code": "unavailable", "message": "No feed now."}})
        LISTENING.add(say)
        told = len(SIGN_OUTS)
    try:
        call.close_connection = True
        call.send_response(200)
        call.send_header("content-type", "text/event-stream")
        call.send_header("connection", "close")
        call.end_headers()
        call.wfile.write(b"event: reset\ndata: {}\nid: %d\n\nevent: ready\ndata: {}\n\n" % told)
        while True:
            try:
                last = say.get(timeout=15)
            except queue.Empty:
                call.wfile.write(b": heartbeat\n\n")
                continue
            if last is None:
                return STREAMED
            for told in range(told + 1, last + 1):
                call.wfile.write(b'event: signed_out\ndata: {"account_uuid":"%s"}\nid: %d\n\n' % (SIGN_OUTS[told - 1].encode(), told))
    except OSError:
        return STREAMED
    finally:
        with LOCK:
            LISTENING.discard(say)


@route("POST", "/v1/events/ack")
def acknowledge(call):
    return {}


@route("GET", "/.well-known/openid-configuration")
def discovery(call):
    return {"issuer": ISSUER, "authorization_endpoint": "https://accounts.example/authorize",
            "token_endpoint": "https://accounts.example/v1/oauth/token", "jwks_uri": "https://accounts.example/.well-known/jwks.json"}


@route("POST", "/v1/oauth/token")
def token(call):
    """As Silicon Accounts does it: a refresh token works once. The same key gets the same answer again, a second call with
    that key while the first still runs gets 409, and an old token with any other key signs the whole family out."""
    form = dict(urllib.parse.parse_qsl(call.body.decode()))
    key = call.headers.get("idempotency-key", "")
    with LOCK:
        if key in ANSWERS:
            if ANSWERS[key] is None:
                log("refresh_conflict" if form["grant_type"] == "refresh_token" else "exchange_conflict")
                raise Refused(409, {"error": "refresh_in_progress", "error_description": "Retry the original operation."})
            return ANSWERS[key]
        if form["grant_type"] == "refresh_token":
            old = REFRESH.get(form["refresh_token"])
            if not old or old["family"] in FAMILIES_ENDED:
                raise Refused(400, {"error": "invalid_grant", "error_description": "This sign-in has ended."})
            if old["used"]:
                end(old["family"], old["name"])
                log("family_ended", name=old["name"])
                raise Refused(400, {"error": "invalid_grant", "error_description": "This refresh token was used before."})
            old["used"] = True
            name, family = old["name"], old["family"]
        else:
            once = form.get("slt") or form.get("code") or ""
            if once.count("-") < 2 or once in USED:
                raise Refused(400, {"error": "invalid_grant", "error_description": "That token is not valid."})
            USED.add(once)
            name, family = once.split("-")[1], once
        if key:
            ANSWERS[key] = None
    log("refresh" if form["grant_type"] == "refresh_token" else "exchange", name=name)
    time.sleep(0.15)
    answer = signed_in(name, family)
    with LOCK:
        if key:
            ANSWERS[key] = answer
    return answer


def holder(access):
    found = ACCESS.get(access)
    return None if not found or found["family"] in FAMILIES_ENDED else found


@route("POST", "/v1/oauth/introspect")
def introspect(call):
    there()
    found = holder(dict(urllib.parse.parse_qsl(call.body.decode())).get("token"))
    return {"active": bool(found), **({"sub": account(found["name"])["uuid"], "exp": found["exp"], "token_type": "access_token"} if found else {})}


@route("POST", "/v1/oauth/revoke")
def revoke(call):
    found = holder(dict(urllib.parse.parse_qsl(call.body.decode())).get("token"))
    if found:
        end(found["family"], found["name"])
    return {}


def bearer(call):
    there()
    found = holder(call.headers.get("authorization", "").removeprefix("Bearer "))
    if not found:
        raise Refused(401, {"error": {"code": "invalid_token", "message": "Sign in."}})
    return account(found["name"])


@route("GET", "/v1/userinfo")
def userinfo(call):
    return bearer(call)


@route("GET", "/v1/accounts/by-id/{id}")
def by_id(call, public_id):
    return known("id", urllib.parse.unquote(public_id))


@route("GET", "/v1/accounts/{uuid}/silicons")
def silicons(call, owner):
    return {"items": [a for a in list(ACCOUNTS.values()) if a.get("custodian", {}).get("uuid") == owner], "next_cursor": None}


@route("GET", "/v1/accounts/{uuid}")
def by_uuid(call, wanted):
    return known("uuid", wanted)


def known(field, value):
    for found in list(ACCOUNTS.values()):
        if found[field] == value:
            return found
    raise Refused(404, {"error": {"code": "account_not_found", "message": "No such account."}})


@route("GET", "/v1/apps/{app}/public")
def app_public(call, app):
    if app not in APPS:
        raise Refused(404, {"error": {"code": "app_not_found", "message": "No such app."}})
    return {"app_id": app, "name": APPS[app]}


@route("POST", "/v1/proofs/app-verification")
def issue_proof(call):
    return {"proof_id": "prf_1", "kind": "app_verification", "proof_token": "proof-silicon-payments", "expires_at": stamp(300)}


@route("POST", "/v1/proofs/verify")
def verify_proof(call):
    app = json.loads(call.body)["proof_token"].removeprefix("proof-")
    if app not in APPS:
        return {"valid": False}
    return {"valid": True, "proof_id": "prf_2", "kind": "app_verification", "expires_at": stamp(300), "issuing_app": {"app_id": app, "name": app},
            "receiving_app": {"app_id": "silicon-payments", "name": "Silicon Payments"}, "user": None, "scopes": ["payments.sell"]}


# ---- Silicon Organizations, Apps and Ting

@route("GET", "/v1/integrations/silicon-payments/me")
def organizations(call):
    org = org_of(bearer(call))
    return {"organizations": [{"org_id": org["org_id"], "name": org["name"], "capabilities": {"admin": org["admin"]}}] if org else []}


def org_of(who):
    return next((org for name, org in SETTINGS["orgs"].items() if name in ACCOUNTS and ACCOUNTS[name] is who), None)


@route("GET", "/v1/integrations/silicon-payments/orgs/{org}")
def members(call, org):
    mine = org_of(bearer(call))
    if not mine or mine["org_id"] != org:
        raise Refused(403, {"error": {"code": "not_a_member", "message": "Not your org."}})
    return {"members": [{"uuid": account(name)["uuid"], "id": account(name)["id"], "admin": o["admin"]} for name, o in SETTINGS["orgs"].items() if o["org_id"] == org]}


@route("GET", "/v1/apps/{app}/authors")
def authors(call, app):
    return {"items": [{"uuid": account(name)["uuid"], "id": account(name)["id"]} for name in SETTINGS["authors"].get(app, [])]}


@route("GET", "/v1/authors/{uuid}")
def apps_of(call, uuid):
    return {"items": [{"app_id": app, "name": APPS[app]} for app, names in SETTINGS["authors"].items() if any(account(n)["uuid"] == uuid for n in names)]}


@route("POST", "/v1/apps/{app}/types")
def ting_type(call, app):
    return {}


@route("POST", "/v1/tings")
def ting(call):
    body = json.loads(call.body)
    log("ting", to=body["for"], key=body["key"], type=body["type"])
    time.sleep(0.02)
    return {}


# ---- everybody else

@route("GET", "/fx")
def rates(call):
    return {"rates": {"USD": 1, "INR": 90.0, "EUR": 0.9}}


@route("POST", "/email")
def email(call):
    body = json.loads(call.body)
    log("email", to=body["To"], subject=body["Subject"])
    time.sleep(0.02)
    return {}


@route("POST", "/seller/hook")
def seller_hook(call):
    with LOCK:
        fails = SETTINGS["hook_fails"] > 0
        SETTINGS["hook_fails"] -= fails
    log("webhook", event=call.headers.get("x-payments-event-id"), type=call.headers.get("x-payments-event-type"), body=call.body.decode(),
        timestamp=call.headers.get("x-payments-timestamp"), signature=call.headers.get("x-payments-signature"), refused=fails)
    time.sleep(0.02)
    if fails:
        raise Refused(500, {"error": "The seller's server has a bad day."})
    return {}


# ---- Razorpay

def refuse(why):
    raise Refused(400, {"error": {"code": "BAD_REQUEST_ERROR", "description": why}})


@route("POST", "/rzp/orders")
def make_order(call):
    body = json.loads(call.body)
    with LOCK:
        log("order", receipt=body["receipt"], notes=body.get("notes", {}), refused=SETTINGS["refuse_receipts"])
        if SETTINGS["refuse_receipts"]:
            refuse("Duplicate request")
        order = {"id": "order_" + secrets.token_hex(7), "status": "created", **body}
        ORDERS[order["id"]] = order
    time.sleep(0.02)
    return order


def pay(order, status):
    payment = {"id": "pay_" + secrets.token_hex(7), "entity": "payment", "order_id": order["id"], "amount": order["amount"], "currency": order["currency"],
               "status": status, "method": "card", "international": False, "card": {"network": "Visa", "type": "credit"}, "created_at": int(time.time() + SETTINGS["clock"]),
               **({"token_id": "token_" + secrets.token_hex(7)} if order.get("token") else {}),
               **({"error_description": "The bank declined it."} if status == "failed" else {})}
    with LOCK:
        PAYMENTS[payment["id"]] = payment
    return payment


def shown(payment):
    fee = payment["amount"] * 236 // 10_000 if payment["status"] == "captured" else None
    return {**payment, "fee": fee, "tax": fee and fee * 18 // 118, "amount_refunded": sum(r["amount"] for r in REFUNDS if r["payment_id"] == payment["id"])}


@route("GET", "/rzp/orders/{id}/payments")
def order_payments(call, order):
    return {"items": [shown(p) for p in list(PAYMENTS.values()) if p["order_id"] == order]}


@route("POST", "/rzp/payments/create/recurring")
def recurring(call):
    """Counted before the wait, as money that has left the card before our answer arrives. It never refuses a repeat:
    the tests have to show that Payments does not ask twice, not that Razorpay would refuse it."""
    body = json.loads(call.body)
    order = ORDERS[body["order_id"]]
    payment = pay(order, SETTINGS["charge_status"])
    log("charge", order=order["id"], payment=payment["id"], notes=order.get("notes", {}), caller=call.client_address[0])
    time.sleep(SETTINGS["charge_wait"] or 0.02)
    return {"razorpay_payment_id": payment["id"], "razorpay_order_id": order["id"]}


@route("POST", "/rzp/payments/{id}/capture")
def capture(call, payment_id):
    with LOCK:
        payment = PAYMENTS[payment_id]
        done = payment["status"] == "authorized"
        log("capture", payment=payment_id, done=done, caller=call.client_address[0])
        if done:
            payment["status"] = "captured"
    time.sleep(0.03)
    return shown(payment) if done else refuse("This payment has already been captured")


@route("POST", "/rzp/payments/{id}/refund")
def refund(call, payment_id):
    body = json.loads(call.body)
    with LOCK:
        left = SETTINGS["refunds_left"]
        if SETTINGS["refund_status"] == "refused" or left == 0:
            refuse("The refund amount is not allowed")
        SETTINGS["refunds_left"] = left and left - 1
    if SETTINGS["refund_status"] == "lost":  # it arrives and nothing comes of it
        log("refund_lost", payment=payment_id, amount=body["amount"])
        time.sleep(SETTINGS["refund_wait"])
        refuse("Try again")
    made = {"id": "rfnd_" + secrets.token_hex(7), "payment_id": payment_id, "status": "processed", "created_at": int(time.time()), **body}
    with LOCK:
        REFUNDS.append(made)
        log("refund", payment=payment_id, amount=body["amount"])
    time.sleep(SETTINGS["refund_wait"])
    return made


@route("GET", "/rzp/payments/{id}/refunds")
def refunds_of(call, payment_id):
    return {"items": [r for r in REFUNDS if r["payment_id"] == payment_id]}


@route("GET", "/rzp/payments/{id}")
def payment(call, payment_id):
    return shown(PAYMENTS[payment_id]) if payment_id in PAYMENTS else refuse("The id provided does not exist")


@route("GET", "/rzp/payments")
def payments_between(call):
    query = dict(urllib.parse.parse_qsl(call.query))
    found = [shown(p) for p in list(PAYMENTS.values()) if int(query["from"]) <= p["created_at"] <= int(query["to"])]
    wait = SETTINGS["check_wait"] or 0.05
    log("reconcile", since=int(query["from"]))
    time.sleep(wait)
    return {"items": found[int(query["skip"]):][:int(query["count"])]}


@route("GET", "/rzp/refunds")
def refunds_between(call):
    query = dict(urllib.parse.parse_qsl(call.query))
    found = [r for r in list(REFUNDS) if int(query["from"]) <= r["created_at"] <= int(query["to"])]
    return {"items": found[int(query["skip"]):][:int(query["count"])]}


@route("POST", "/rzp/customers")
def make_customer(call):
    return {"id": "cust_" + secrets.token_hex(7)}


@route("GET", "/rzp/customers/{id}")
def customer(call, customer_id):
    return {"id": customer_id, "contact": "+910000000000"}


@route("DELETE", "/rzp/customers/{customer}/tokens/{token}")
def end_token(call, customer_id, token_id):
    log("token_ended", token=token_id)
    return {"deleted": True}


# ---- for the tests themselves; never counted and never delayed

@route("GET", "/control/counts")
def counts(call):
    return dict(COUNTS)


@route("POST", "/control/reset")
def reset(call):
    with LOCK:
        COUNTS.clear()
        LOG.clear()
    return {}


@route("GET", "/control/log")
def read_log(call):
    return {"items": list(LOG)}


@route("POST", "/control/set")
def change(call):
    with LOCK:
        SETTINGS.update(json.loads(call.body))
        if SETTINGS["feed"] == "down":
            for listener in LISTENING:
                listener.put(None)
    return SETTINGS


@route("POST", "/control/pay")
def pay_order(call):
    body = json.loads(call.body)
    return pay(ORDERS[body["order_id"]], body["status"])


@route("POST", "/control/payment")
def show_payment(call):
    body = json.loads(call.body)
    PAYMENTS[body["id"]]["status"] = body["status"]
    return PAYMENTS[body["id"]]


@route("POST", "/control/sign-out")
def sign_out(call):
    name = json.loads(call.body)["name"]
    for family in {s["family"] for s in list(ACCESS.values()) if s["name"] == name} - FAMILIES_ENDED:
        end(family, name)
    return {}


STREAMED = object()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def answer(self):
        self.body = self.rfile.read(int(self.headers.get("content-length") or 0))
        path, _, self.query = self.path.partition("?")
        status, body = 404, {"error": {"code": "not_found", "message": f"The stand-in does not know {self.command} {path}."}}
        for method, name, pattern, handler in ROUTES:
            match = pattern.match(path)
            if method == self.command and match:
                if not name.startswith("/control/"):
                    with LOCK:
                        COUNTS[f"{method} {name}"] += 1
                    time.sleep(SETTINGS["delay_ms"] / 1000)
                try:
                    status, body = 200, handler(self, *match.groups())
                except Refused as refused:
                    status, body = refused.status, refused.body
                break
        else:
            COUNTS[f"unknown: {self.command} {path}"] += 1
        if body is STREAMED:
            return
        raw = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    do_GET = do_POST = do_DELETE = answer


class Server(ThreadingHTTPServer):
    request_queue_size = 256
    daemon_threads = True

    def handle_error(self, request, client_address):
        pass  # a copy that is killed in the middle of a call


def hang_up(port):
    door = socket.create_server(("0.0.0.0", port), backlog=64)
    while True:
        caller, _ = door.accept()
        with caller:
            caller.settimeout(2)
            try:
                name = re.search(rb"[a-z0-9-]+(\.[a-z0-9-]+)*\.com", caller.recv(4096))
            except OSError:
                name = None
            log("https", host=name.group().decode() if name else "unknown")


if __name__ == "__main__":
    options = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    options.add_argument("--port", type=int, default=9000)
    options.add_argument("--delay-ms", type=int, default=0, help="added to every answer")
    options.add_argument("--https-port", type=int)
    options = options.parse_args()
    if options.https_port:
        threading.Thread(target=hang_up, args=(options.https_port,), daemon=True).start()
    SETTINGS["delay_ms"] = options.delay_ms
    Server(("0.0.0.0", options.port), Handler).serve_forever()
