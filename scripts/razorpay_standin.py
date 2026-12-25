#!/usr/bin/env python3
"""Stands in for ONE Razorpay call on a local test stack: charging an approval again (payments/create/recurring).

Razorpay answers that call "URL not found" until its support enables the feature on the account. This passes every
other request to the real Razorpay untouched. For that one call it checks the approval the way Razorpay would (the
token belongs to the customer, is confirmed, and allows the amount), pays the real order with Razorpay's test checkout,
and answers in the shape Razorpay documents. So the server's own success path runs against a real test payment.

    python3 scripts/razorpay_standin.py &                                   # port 8861
    PAYMENTS_RAZORPAY_URL=http://127.0.0.1:8861/v1 python3 scripts/dev.py api
    python3 scripts/acceptance.py mandates

It can also lose or change one answer, which test mode never does and a live network sometimes will: POST /fault with
{"method", "path" (a part of it), and "status" (the request is done, but its answer is lost), "refuse" (it is not done
and this status is answered) or "body" (fields put over the real answer)}. Used by `acceptance.py lost_answers`.

With STANDIN_WAIT=1 (set for this and for acceptance.py) the charge is accepted but not paid, the way a live bank
takes 25 to 36 hours: the server has to wait, charge once, and renew when the order is paid later.
"""
import json
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import lab

PORT = 8861
FAULTS = []


def charge(body):
    # Looked up by id: since 2026-12-10 Razorpay's list of a customer's tokens comes back empty in test mode.
    token = lab.razorpay("GET", f"/customers/{body.get('customer_id')}/tokens/{body.get('token')}")
    if not token.get("id") or (token.get("recurring_details") or {}).get("status") != "confirmed":
        return 400, {"error": {"code": "BAD_REQUEST_ERROR", "description": "The token is not a confirmed approval of this customer."}}
    if int(body["amount"]) > int(token.get("max_amount") or 0):
        return 400, {"error": {"code": "BAD_REQUEST_ERROR", "description": "The amount is more than the approval allows."}}
    if os.environ.get("STANDIN_WAIT"):
        return 200, {"razorpay_payment_id": None, "razorpay_order_id": body["order_id"], "razorpay_signature": None}
    paid = lab.razorpay_pay(body["order_id"], int(body["amount"]), body["currency"])
    if not paid.get("razorpay_payment_id"):
        return 400, {"error": {"code": "BAD_REQUEST_ERROR", "description": f"The test payment did not go through: {json.dumps(paid)[:200]}"}}
    return 200, {k: paid.get(k) for k in ("razorpay_payment_id", "razorpay_order_id", "razorpay_signature")}


class Handler(BaseHTTPRequestHandler):
    def answer(self):
        raw = self.rfile.read(int(self.headers.get("content-length") or 0))
        if self.path == "/fault":
            FAULTS.append(json.loads(raw))
            return self.reply(200, {"faults": len(FAULTS)})
        fault = next((f for f in FAULTS if f["method"] == self.command and f["path"] in self.path), None)
        if fault:
            FAULTS.remove(fault)
        if fault and "refuse" in fault:
            return self.reply(fault["refuse"], {"error": {"code": "BAD_REQUEST_ERROR", "description": "Refused by the stand-in."}})
        if self.command == "POST" and self.path == "/v1/payments/create/recurring":
            status, parsed = charge(json.loads(raw))
            print(f"stood in for payments/create/recurring: {status} {json.dumps(parsed)[:120]}", flush=True)
        else:
            headers = {k: v for k, v in self.headers.items() if k.lower() in ("authorization", "content-type")}
            status, parsed, _ = lab.http(self.command, "https://api.razorpay.com" + self.path, headers=headers) if not raw else \
                lab.http(self.command, "https://api.razorpay.com" + self.path, json.loads(raw), headers)
        if fault:
            status, parsed = fault.get("status", status), {**parsed, **fault.get("body", {})}
        self.reply(status, parsed)

    def reply(self, status, parsed):
        out = json.dumps(parsed).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = answer

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    assert lab.KEY_ID.startswith("rzp_test_"), "the stand-in only ever runs with Razorpay test keys"
    print(f"razorpay stand-in on http://127.0.0.1:{PORT}/v1", flush=True)
    ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1]) if len(sys.argv) > 1 else PORT), Handler).serve_forever()
