#!/usr/bin/env python3
"""What each kind of transaction really costs, and what is left of the fee, measured against Razorpay's test mode.

    python3 scripts/numbers.py          # every case; needs the local stack and the Razorpay test keys

Each case is a new buyer who adds money one way and spends it at demo-write. The cost is what Razorpay itself
reports for that payment. Writes .dev/numbers.json and prints a table. Run it after acceptance.py, which approves
the seller.
"""
import json

import acceptance
from acceptance import checkout, cost_of, seller, sold
from lab import *

# The fee Team of Silicons keeps on a sale, by where the buyer adds money from: before an app's first $2,000, and after.
FEES = {"IN": (250, 450), "elsewhere": (500, 700)}
ROWS = []


def fee(cents, bps):
    return (cents * bps + 5000) // 10000


def case(label, country, method, add, spend, refund=False, send_back=False, by_silicon=False):
    """One buyer, one top-up, at most one sale. Records the row; a case that can't be paid is recorded as such."""
    s = seller()
    who = carbon("num")
    p = Pay(who)
    r = p.add_money(add, country=country, method=method)
    if not r.get("paid"):
        ROWS.append({"case": label, "paid": False, "why": str(r.get("failed", r))[:160]})
        print(f"  -- {label}: not paid ({ROWS[-1]['why']})")
        return
    t = cost_of(r["topup"])
    kept = sale_fee_bps = 0
    if spend:
        buyer = p
        if by_silicon:
            agent = silicon(who, "numsi")
            p.put(f"/v1/budgets/{urllib.parse.quote(agent['id'])}", {"mode": "live", "cents": spend, "kind": "shared", "cadence": "once"})
            buyer = Pay(agent)
        c = checkout(s, "demo-write", name=label, cents=spend)
        pay = sold(s, "demo-write", buyer.post(f"/v1/checkouts/{c['id']}/pay")["payment"])
        sale_fee_bps, kept = pay["fee_bps"], pay["fee_cents"]
        if refund:
            s.post(f"/v1/apps/demo-write/payments/{pay['id']}/refund", {"reason": "Numbers run"})
            kept = sold(s, "demo-write", pay)["fee_cents"] - sold(s, "demo-write", pay)["fee_refunded_cents"]
    if send_back:
        back = acceptance.ADMIN.post(f"/v1/admin/balances/{p.get('/v1/balance')['balance_id']}/refund-unused", {"reason": "Numbers run"}, expect=None)
        t = cost_of(r["topup"])
        t["sent_back"] = back.get("error", {}).get("code") or "sent back"
    # A refund at Razorpay takes back the same rupees the payment brought in (scripts/refund_cost.py), so the rate loss goes with it.
    t["fx_loss_cents"] = (t["fx_loss_cents"] or 0) * (t["cents"] - t.get("refunded_cents", 0)) // t["cents"]
    gst_on_fee = round(t["cost_cents"] * t["rzp_tax_paise"] / t["rzp_fee_paise"]) if t["rzp_fee_paise"] else 0
    low, high = FEES["IN" if country == "IN" else "elsewhere"]
    row = {
        "case": label, "paid": True, "country": country, "method": t["method"], "card": " ".join(filter(None, [t.get("card_network"), t.get("card_type"), "intl" if t.get("international") else None])),
        "buyer_paid": f"{t['paid_minor'] / 100:.2f} {t['currency']}", "buyer_tax": f"{t['tax_minor'] / 100:.2f}",
        "credited_cents": add, "rzp_fee_paise": t["rzp_fee_paise"], "rzp_tax_paise": t["rzp_tax_paise"],
        "rzp_fee_pct_of_charge": round(100 * t["rzp_fee_paise"] / t["settled_paise"], 3) if t["settled_paise"] else None,
        "cost_cents": t["cost_cents"], "gst_on_fee_cents": gst_on_fee, "fx_loss_cents": t["fx_loss_cents"],
        "all_in_cents": t["cost_cents"] + t["fx_loss_cents"], "all_in_pct_of_credit": round(100 * (t["cost_cents"] + t["fx_loss_cents"]) / add, 2),
        "spent_cents": spend, "fee_bps": sale_fee_bps, "fee_kept_cents": kept,
        "margin_cents": kept - t["cost_cents"] - t["fx_loss_cents"],
        "margin_if_gst_claimed_cents": kept - t["cost_cents"] + gst_on_fee - t["fx_loss_cents"],
        # The same sale under each fee step, had every credited dollar been spent and nothing refunded.
        "margin_at_first_fee_cents": fee(add, low) - t["cost_cents"] - t["fx_loss_cents"],
        "margin_at_standard_fee_cents": fee(add, high) - t["cost_cents"] - t["fx_loss_cents"],
        "note": t.get("sent_back", "refunded" if refund else ""),
    }
    ROWS.append(row)
    print(f"  ok {label}: paid {row['buyer_paid']}, cost {row['cost_cents']}c + fx {row['fx_loss_cents']}c = {row['all_in_pct_of_credit']}% of ${add / 100:.2f}; fee kept {kept}c ({sale_fee_bps / 100}%); margin {row['margin_cents']}c")


def main():
    acceptance.ADMIN = Pay(admin())
    for args in [
        ("India, UPI, $10", "IN", "upi", 1000, 1000),
        ("India, UPI, $1", "IN", "upi", 100, 100),
        ("India, UPI, $200", "IN", "upi", 20000, 20000),
        ("India, netbanking, $10", "IN", "netbanking", 1000, 1000),
        ("India, Visa (India), $10", "IN", "visa_in", 1000, 1000),
        ("India, Mastercard (India), $50", "IN", "mastercard_in", 5000, 5000),
        ("India, RuPay, $10", "IN", "rupay_in", 1000, 1000),
        ("India, foreign Visa paying rupees, $25", "IN", "visa_intl", 2500, 2500),
        ("US, Visa, $25 in USD", "US", "visa_intl", 2500, 2500),
        ("US, Mastercard, $25 in USD", "US", "mastercard_intl", 2500, 2500),
        ("US, Visa, $200 in USD", "US", "visa_intl", 20000, 20000),
        ("Germany, Visa, $25 in EUR", "DE", "visa_intl", 2500, 2500),
        ("UK, Visa, $25 in GBP", "GB", "visa_intl", 2500, 2500),
        ("Singapore, Visa, $25 in SGD", "SG", "visa_intl", 2500, 2500),
    ]:
        try:
            case(*args)
        except Exception as e:  # one broken case must not hide the others
            ROWS.append({"case": args[0], "paid": False, "why": repr(e)[:200]})
            print(f"  -- {args[0]}: {e!r}")
    for label, kw in [
        ("India, UPI, $20 added, a Silicon spends $10 from its budget", dict(country="IN", method="upi", add=2000, spend=1000, by_silicon=True)),
        ("US, Visa, $100 added, $10 spent", dict(country="US", method="visa_intl", add=10000, spend=1000)),
        ("India, UPI, $10 spent, then refunded by the seller", dict(country="IN", method="upi", add=1000, spend=1000, refund=True)),
        ("US, Visa, $25 spent, then refunded by the seller", dict(country="US", method="visa_intl", add=2500, spend=2500, refund=True)),
        ("India, UPI, $10 added, never spent, sent back by an admin", dict(country="IN", method="upi", add=1000, spend=0, send_back=True)),
        ("US, Visa, $25 added, never spent, sent back by an admin", dict(country="US", method="visa_intl", add=2500, spend=0, send_back=True)),
    ]:
        try:
            case(label, **kw)
        except Exception as e:
            ROWS.append({"case": label, "paid": False, "why": repr(e)[:200]})
            print(f"  -- {label}: {e!r}")
    (ROOT / ".dev/numbers.json").write_text(json.dumps(ROWS, indent=1))
    print("\n| Case | Buyer paid | Razorpay took (paise, of it GST) | Cost | FX loss | All in | Fee kept | Margin | Margin at 1st / standard fee |")
    print("|---|---|---|---|---|---|---|---|---|")
    for r in ROWS:
        if not r["paid"]:
            print(f"| {r['case']} | not paid: {r['why'][:80]} |")
            continue
        print(f"| {r['case']} | {r['buyer_paid']} | {r['rzp_fee_paise']} ({r['rzp_tax_paise']}) | {r['cost_cents']}c | {r['fx_loss_cents']}c | {r['all_in_cents']}c = {r['all_in_pct_of_credit']}% | {r['fee_kept_cents']}c | {r['margin_cents']}c | {r['margin_at_first_fee_cents']}c / {r['margin_at_standard_fee_cents']}c |")


if __name__ == "__main__":
    main()
