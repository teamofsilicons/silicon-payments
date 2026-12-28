#!/usr/bin/env python3
"""Helpers for trying Silicon Payments against the local stack (scripts/dev.py) and Razorpay's test mode.

Used by scripts/acceptance.py and scripts/economics.py, and handy in a Python shell:

    from lab import *
    asha = carbon("asha"); pay = Pay(asha); pay.get("/v1/balance")
"""
import base64
import json
import os
import pathlib
import secrets
import time
import urllib.error
import urllib.parse
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parents[1]
# SITE is Silicon Accounts' own, PAGES is Silicon Payments': the server only takes a browser's change from there.
SITE, MESSAGING, API, PAGES = "http://localhost:8850", "http://localhost:8852", "http://localhost:8860", "http://localhost:8861"
RUNTIME = json.loads((ROOT / ".dev/runtime.json").read_text())
ENV = dict(line.split("=", 1) for line in (ROOT / ".env").read_text().splitlines() if "=" in line and not line.startswith("#"))
KEY_ID, KEY_SECRET = ENV["RAZORPAY_KEY_ID"], ENV["RAZORPAY_KEY_SECRET"]


def http(method, url, body=None, headers=None, form=None):
    """One request. Returns (status, parsed body, response headers). Never raises on an HTTP error status."""
    headers = {"accept": "application/json", **(headers or {})}
    data = None
    if form is not None:
        data = urllib.parse.urlencode(form).encode()
        headers["content-type"] = "application/x-www-form-urlencoded"
    elif body is not None:
        data = json.dumps(body).encode()
        headers["content-type"] = "application/json"
    request = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with urllib.request.build_opener(NoRedirect).open(request, timeout=60) as response:
            status, raw, got = response.status, response.read(), response.headers
    except urllib.error.HTTPError as e:
        status, raw, got = e.code, e.read(), e.headers
    try:
        parsed = json.loads(raw) if raw else None
    except ValueError:
        parsed = raw.decode(errors="replace")
    return status, parsed, got


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def unique():
    return secrets.token_hex(4)


# ---- Silicon Accounts (local) ----

def _site(account, method, path, body=None):
    headers = {"origin": SITE, "x-forwarded-for": account["ip"]}
    if account.get("cookies"):
        headers["cookie"] = "; ".join(f"{k}={v}" for k, v in account["cookies"].items())
    if account.get("token"):
        headers["authorization"] = f"Bearer {account['token']}"
    status, parsed, got = http(method, SITE + path, body, headers)
    for line in got.get_all("set-cookie") or []:
        name, _, value = line.split(";")[0].partition("=")
        if value and "max-age=0" not in line.lower():
            account.setdefault("cookies", {})[name.strip()] = value.strip()
    if status >= 300:
        raise RuntimeError(f"Accounts {method} {path} answered {status}: {json.dumps(parsed)[:300]}")
    return parsed


def carbon(label, handle=None):
    """A new Carbon, signed in to the local Silicon Accounts site."""
    t = unique()
    account = {"kind": "carbon", "ip": f"10.{secrets.randbelow(256)}.{secrets.randbelow(256)}.{1 + secrets.randbelow(254)}", "cookies": {}}
    email = f"pay.{label}.{t}@example.test"
    flow = _site(account, "POST", "/v1/flows", {"app_id": "silicon-accounts", "redirect_uri": f"{SITE}/", "state": f"p-{t}", "timezone": "Asia/Kolkata"})["flow"]["id"]
    after = http("GET", f"{MESSAGING}/_messages?limit=1")[1].get("last_seq", 0)
    _site(account, "POST", f"/v1/flows/{flow}/email", {"email": email})
    query = urllib.parse.urlencode({"to": email, "after": after, "subject": "is your Silicon Accounts code", "timeout_ms": 15000})
    code = http("GET", f"{MESSAGING}/_messages/wait?{query}")[1]["code"]
    prefill = _site(account, "POST", f"/v1/flows/{flow}/verify", {"code": code})["flow"]["signup"]
    _site(account, "POST", f"/v1/flows/{flow}/signup", {"display_name": label.title(), "id": f"c:{handle or f'{label}_{t}'}", "timezone": prefill["timezone"], "dob": prefill["dob"]})
    me = _site(account, "GET", "/v1/me")
    return {**account, "email": email, "id": me["id"], "uuid": me["uuid"], "display_name": me["display_name"], "pfp_url": me["pfp_url"]}


def admin():
    """The Team of Silicons admin of the local stack (c:tosadmin, see PAYMENTS_ADMINS in scripts/dev.py). Made once, then reused."""
    path = ROOT / ".dev/lab-admin.json"
    if path.exists():
        account = json.loads(path.read_text())
        if http("GET", f"{SITE}/v1/me", headers={"cookie": "; ".join(f"{k}={v}" for k, v in account["cookies"].items()), "origin": SITE})[0] == 200:
            return account
    account = carbon("tosadmin", handle="tosadmin")
    path.write_text(json.dumps(account))
    path.chmod(0o600)
    return account


def silicon(custodian, label):
    """A new Silicon whose custodian is the given Carbon, signed in with its STK."""
    handle = f"si:{label}_{unique()}"
    created = _site(custodian, "POST", "/v1/me/silicons", {"id": handle, "display_name": label.title(), "timezone": "Asia/Kolkata"})
    account = {"kind": "silicon", "ip": custodian["ip"], "id": handle, "custodian": custodian["uuid"]}
    signed = _site(account, "POST", "/v1/silicons/login", {"id": handle, "stk": created["stk"], "client_label": "payments lab"})
    account["token"] = signed.get("access_token") or signed["tokens"]["access_token"]
    account["uuid"] = _site(account, "GET", "/v1/me")["uuid"]
    return account


def delete_silicon(custodian, account):
    """The custodian deletes their Silicon in Silicon Accounts."""
    _site(custodian, "DELETE", f"/v1/me/silicons/{account['uuid']}", {"confirm": account["id"]})


def proof(app_id="demo-write"):
    """An App verification proof from a seller app to Silicon Payments (what a seller's server sends)."""
    basic = base64.b64encode(f"{app_id}:{RUNTIME['demo_app_secret']}".encode()).decode()
    status, parsed, _ = http("POST", f"{SITE}/v1/proofs/app-verification", {"receiving_app": "silicon-payments", "scopes": ["payments.sell"], "access_ttl_seconds": 1800},
        {"authorization": f"Basic {basic}"})
    if status >= 300:
        raise RuntimeError(f"issuing a proof for {app_id} answered {status}: {parsed}")
    return parsed.get("proof_token") or parsed.get("token") or parsed["proof"]


def directory(orgs=None, authors=None):
    """Sets what the stand-in for Silicon Organizations and Silicon Apps answers (merged into .dev/directory.json)."""
    path = ROOT / ".dev/directory.json"
    data = json.loads(path.read_text()) if path.exists() else {}
    data.setdefault("orgs", {}).update(orgs or {})
    data.setdefault("authors", {}).update(authors or {})
    path.write_text(json.dumps(data, indent=1))


def member(account, role="member"):
    # As Silicon Organizations answers: the name, the photo and the role as two flags come with each member.
    return {"uuid": account["uuid"], "id": account["id"], "kind": account["kind"], "role": role, "owner": role == "owner", "admin": role == "admin",
        "display_name": account.get("display_name"), "pfp_url": account.get("pfp_url")}


# ---- Silicon Payments ----

class Pay:
    """Calls Silicon Payments as one account (signed in with a single-use token) or as a seller app (with a proof)."""

    def __init__(self, account=None, app=None):
        self.account, self.app = account, app
        if app:
            self.auth = f"Proof {proof(app)}"
        else:
            slt = _site(account, "POST", "/v1/me/short-lived-tokens", {"app_id": "silicon-payments"})
            status, signed, _ = http("POST", f"{API}/v1/auth/slt", {"slt": slt.get("slt") or slt.get("token")})
            if status != 200:
                raise RuntimeError(f"signing {account['id']} in to Silicon Payments answered {status}: {signed}")
            self.auth = f"Bearer {signed['session_token']}"

    def call(self, method, path, body=None, key=None, expect=None):
        headers = {"authorization": self.auth}
        if method != "GET":
            headers["idempotency-key"] = key or secrets.token_hex(12)
        status, parsed, got = http(method, API + path, body if body is not None or method == "GET" else {}, headers)
        self.replayed = got.get("idempotent-replayed") == "true"
        if expect is not None:
            code = parsed.get("error", {}).get("code") if isinstance(parsed, dict) else None
            wanted = expect if isinstance(expect, tuple) else (expect,)
            if status not in wanted and code not in wanted:
                raise AssertionError(f"{method} {path} answered {status} {json.dumps(parsed)[:500]}, expected {expect}")
        return parsed

    def get(self, path, expect=200):
        return self.call("GET", path, expect=expect)

    def post(self, path, body=None, expect=(200, 201), key=None):
        return self.call("POST", path, body or {}, key, expect)

    def put(self, path, body=None, expect=200):
        return self.call("PUT", path, body or {}, None, expect)

    def patch(self, path, body=None, expect=200):
        return self.call("PATCH", path, body or {}, None, expect)

    def delete(self, path, expect=200):
        return self.call("DELETE", path, None, None, expect)

    def add_money(self, cents, country="IN", method="upi", succeed=True, **more):
        """Adds money the real way: a top-up, a Razorpay test payment for its order, then the confirmation."""
        topup = self.post("/v1/topups", {"cents": cents, "country": country, **more})
        return self.finish(topup, method, succeed)

    def finish(self, topup, method="upi", succeed=True):
        order = topup.get("razorpay") or topup["topup"].get("razorpay") or {}
        top = topup.get("topup", topup)
        if top.get("mode") == "test" or not order:
            return self.post(f"/v1/topups/{top['id']}/confirm", {})
        extra = {"customer_id": order["customer_id"], "recurring": 1} if order.get("recurring") else None
        paid = razorpay_pay(order["order_id"], order["amount"], order["currency"], method, succeed=succeed, extra=extra)
        if paid.get("error") == "timed out":
            # Razorpay's test bank sometimes never answers. A person would try again, then look whether it went through.
            paid = razorpay_pay(order["order_id"], order["amount"], order["currency"], method, succeed=succeed, extra=extra)
        if not paid.get("razorpay_payment_id"):
            checked = self.post(f"/v1/topups/{top['id']}/check", {}, expect=None) if succeed else {}
            return checked if checked.get("paid") else {"failed": paid, "topup": top}
        return self.post(f"/v1/topups/{top['id']}/confirm", {"razorpay_payment_id": paid["razorpay_payment_id"], "razorpay_signature": paid["razorpay_signature"]})


def dev(path, body=None):
    status, parsed, _ = http("POST" if body is not None else "GET", f"{API}/v1/dev/{path}", body)
    if status >= 300:
        raise RuntimeError(f"/v1/dev/{path} answered {status}: {parsed}")
    return parsed


def advance(days):
    """Moves the service's clock forward and runs everything that became due."""
    dev("clock", {"advance_days": days})
    return dev("tick", {})


# ---- Razorpay test mode ----

def razorpay(method, path, body=None):
    basic = base64.b64encode(f"{KEY_ID}:{KEY_SECRET}".encode()).decode()
    return http(method, f"https://api.razorpay.com/v1{path}", body, {"authorization": f"Basic {basic}"})[1]


CARDS = {  # Razorpay's published test cards
    "visa_in": "4100280000001007", "mastercard_in": "5500670000001002", "rupay_in": "6527658900001005",
    "visa_intl": "4012888888881881", "mastercard_intl": "5104060000000008",
    # Razorpay's docs: this Mastercard is for an approval and its repeat charges; the older 4718609108204366 only for the approval.
    "recurring": "5305620000060000", "insufficient_funds": "4100280000080001", "declined": "4100280000060003",
}


def _page(method, url, form=None):
    data = urllib.parse.urlencode(form).encode() if form is not None else None
    request = urllib.request.Request(url, data=data, method=method, headers={"user-agent": "Mozilla/5.0"})
    try:
        with urllib.request.urlopen(request, timeout=60) as response:
            return response.geturl(), response.read().decode(errors="replace")
    except urllib.error.HTTPError as e:
        return url, e.read().decode(errors="replace")


def razorpay_pay(order_id, amount, currency, method="upi", vpa="success@razorpay", succeed=True, extra=None):
    """Pays an order the way Razorpay's checkout does in test mode, without a browser.

    method: upi, netbanking, or the name of a test card in CARDS. Cards and netbanking go through Razorpay's
    demo bank page, where `succeed` picks Success or Failure. Returns what checkout hands back to the page:
    razorpay_payment_id, razorpay_order_id, razorpay_signature. On failure returns {"error": ..., "payment_id": ...}.
    """
    import html
    import re
    form = {"amount": amount, "currency": currency, "order_id": order_id, "email": "buyer@example.test", "contact": "9999999999", **(extra or {})}
    if method == "upi":
        form.update(method="upi", vpa=vpa if succeed else "failure@razorpay")
    elif method == "netbanking":
        form.update(method="netbanking", bank="HDFC")
    else:
        form.update({"method": "card", "card[number]": CARDS[method], "card[expiry_month]": "12", "card[expiry_year]": "30", "card[cvv]": "123", "card[name]": "Test Buyer"})
    for wait in (0, 5, 10, 20, 30):  # Razorpay limits how fast its test checkout can be used
        time.sleep(wait)
        status, created, _ = http("POST", f"https://api.razorpay.com/v1/payments/create/ajax?key_id={KEY_ID}", form=form)
        if "Too many requests" not in json.dumps(created):
            break
    payment = (created or {}).get("payment_id") or (created or {}).get("razorpay_payment_id")
    if not payment:
        return {"error": created}
    step = (created or {}).get("request")
    if created.get("type") == "otp" and created.get("submit_url"):
        # Razorpay's test bank accepts any code for a card that asks for one.
        _page("POST", created["submit_url"], {"otp": "123456" if succeed else "0"})
        step = None
    if step and method != "upi" and not step.get("url"):
        return {"error": "this method asks for an OTP page; use a browser", "payment_id": payment}
    if step and method != "upi":
        if step["url"].endswith("/dcc_info"):
            # An international card is offered its home currency at a markup; a buyer pays in the price's currency.
            url, body = _page("GET", f"{step['url']}?key_id={KEY_ID}")
            info = json.loads(re.search(r"var data = (\{.*?\});\s", body, re.S).group(1))["dcc_info"]
            mine = info["all_currencies"][currency]
            url, body = _page("POST", url.split("/dcc_info")[0] + "/updateAndRedirect", {"currency_request_id": info["currency_request_id"], "dcc_currency": currency,
                "amount": mine["amount"], "forex_rate": mine["forex_rate"], "fee": mine.get("fee", 0), "conversion_percentage": mine.get("conversion_percentage", 0)})
        else:
            url, body = _page(step.get("method", "post").upper(), step["url"], step.get("content") or {})
        for _ in range(6):
            found = re.search(r"<form([^>]*)>(.*?)</form>", body, re.S | re.I)
            if not found:
                break
            attrs = dict(re.findall(r'(\w+)=["\']([^"\']*)["\']', found.group(1)))
            if "action" not in attrs:
                break
            fields = {}
            for tag in re.findall(r"<input([^>]*)>", found.group(2), re.I):
                field = dict(re.findall(r'([\w-]+)=["\']([^"\']*)["\']', tag))
                if field.get("name"):
                    fields[field["name"]] = html.unescape(field.get("value", ""))
            if "success" in fields:
                fields["success"] = "S" if succeed else "F"
                if "emandate_success" in fields:
                    fields["emandate_success"] = "S"
            url, body = _page(attrs.get("method", "post").upper(), urllib.parse.urljoin(url, html.unescape(attrs["action"])), fields)
    for _ in range(40):
        status, state, _ = http("GET", f"https://api.razorpay.com/v1/payments/{payment}/status?key_id={KEY_ID}")
        if isinstance(state, dict) and state.get("razorpay_signature"):
            return state
        if "Too many requests" in json.dumps(state):
            time.sleep(5)
            continue
        if isinstance(state, dict) and (state.get("status") == "failed" or state.get("error")):
            return {"error": state, "payment_id": payment}
        time.sleep(1.5)
    return {"error": "timed out", "payment_id": payment}


def usd(cents):
    return f"${cents / 100:,.2f}"


if __name__ == "__main__":
    print(json.dumps({"accounts": http("GET", f"{SITE}/v1/meta")[0], "payments": http("GET", f"{API}/healthz")[1]}))
