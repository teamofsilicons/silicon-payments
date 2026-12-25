#!/usr/bin/env python3
"""What a full refund takes out of the Razorpay test balance, in rupees, next to what the payment put in.

Razorpay's refund answer has no rupee amount for a payment in another currency, so this reads the account balance
before the payment, after it, and after the refund. Run it while nothing else is paying on the account.

    python3 scripts/refund_cost.py
"""
import json
import time

import lab

def balance():
    return lab.razorpay("GET", "/balance")["balance"]

def settle(before, changed=True):
    for _ in range(15):
        now = balance()
        if (now != before) == changed:
            break
        time.sleep(2)
    time.sleep(3)
    return balance()

out = []
for label, currency, amount, method in [("US Visa, $25 in USD", "USD", 2500, "visa_intl"), ("Visa, 23.01 EUR", "EUR", 2301, "visa_intl"), ("India UPI, 1095.24 INR", "INR", 109524, "upi")]:
    b0 = balance()
    order = lab.razorpay("POST", "/orders", {"amount": amount, "currency": currency, "receipt": "refund-cost", "payment_capture": 1})
    paid = lab.razorpay_pay(order["id"], amount, currency, method)
    pid = paid.get("razorpay_payment_id")
    if not pid:
        print(label, "payment failed", json.dumps(paid)[:300]); continue
    b1 = settle(b0)
    txn = lab.razorpay("GET", f"/payments/{pid}/transaction")
    refund = lab.razorpay("POST", f"/payments/{pid}/refund", {"amount": amount})
    b2 = settle(b1)
    row = {"case": label, "payment": pid, "refund": refund.get("id"), "refund_status": refund.get("status"), "base_paise": txn.get("amount"), "fee_paise": txn.get("fee"), "tax_paise": txn.get("tax"),
           "credited_paise": b1 - b0, "refund_debit_paise": b1 - b2, "net_paise": b2 - b0}
    out.append(row); print(json.dumps(row), flush=True)
