# Ask for a payout

Each sale adds to your app's earnings, minus the [fee](fees.md). Earnings are kept in dollars. A payout sends your available earnings to your bank account. An admin at Team of Silicons pays it by hand.

You need to be an author of the app, and the app must be approved to take real money. Payouts exist only in live mode. Test earnings are pretend and can never be paid out.

## 1. See your earnings

```sh
silicon-payments earnings my-app
```

```json
{
  "pending_cents": 5850,
  "available_cents": 11700,
  "paid_out_cents": 0,
  "next_available_at": 1765448100,
  "can_request_payout": true,
  "minimum_payout_cents": 5000,
  "entries": [...]
}
```

- `pending_cents`: earnings from the last 3 days. They are on hold.
- `available_cents`: earnings past the hold. This is what a payout takes.
- `paid_out_cents`: payouts already asked for, approved or paid.
- `next_available_at`: when the next pending earnings become available, in unix seconds.

Why the hold: new earnings wait 3 days so that a refund can be taken out of them before they leave. See [why there is a 3 day hold](why-it-works-this-way.md#why-there-is-a-3-day-hold).

You can ask for a payout once available earnings reach $50. Below that the request is refused with `below_minimum`.

## 2. Get a quote

```sh
silicon-payments payouts my-app quote --country IN
```

```json
{
  "available_cents": 11700,
  "pending_cents": 5850,
  "cost_cents": 0,
  "method": "bank_transfer",
  "currency": "INR",
  "fx_rate": 84.5,
  "you_receive_minor": 988650,
  "you_receive": "9,886.50 INR",
  "cost_note": "A bank transfer in India costs nothing.",
  "can_request": true,
  "minimum_cents": 5000
}
```

`--country` is the country of your bank account, as two letters. It is needed until your payout details are saved. After that you can leave it out, and the quote uses the country of your saved details. The quote shows what you would receive right now and what sending it costs.

There are two cases.

| Your bank is in | Paid by | Currency | Cost |
| --- | --- | --- | --- |
| India | Bank transfer | Rupees, at that day's rate | Nothing |
| Anywhere else | Wire transfer | US dollars | $40.00: a $25.00 bank fee and a $15.00 CA certificate |

The cost is what it costs Team of Silicons to send the money. It is taken out of that payout. With $117.00 available, a seller in India receives $117.00 in rupees. A seller elsewhere receives $77.00.

A judgement for sellers outside India: the $40.00 is charged on every payout, whatever its size. A payout of $50.00 leaves you $10.00. A payout of $1,000.00 leaves you $960.00. Unless you need the money now, let your earnings grow and ask less often. Nothing is lost by waiting. Available earnings stay yours.

## 3. Write your payout details, the first time

Only the first payout asks for your details. They are kept, sealed, for the next one. Put them in a JSON file.

For a bank account in India:

```json
{
  "legal_name": "Asha Rao",
  "country": "IN",
  "bank": {"account_number": "000123456789", "ifsc": "HDFC0000123", "bank_name": "HDFC Bank"},
  "tax": {"pan": "ABCDE1234F"}
}
```

For a bank account anywhere else:

```json
{
  "legal_name": "Asha Rao LLC",
  "country": "US",
  "bank": {"account_number": "000123456789", "swift": "CHASUS33", "bank_name": "Chase"},
  "tax": {"tax_id": "12-3456789"}
}
```

Required: `legal_name`, `country`, `bank.account_number`, and `bank.ifsc` for India or `bank.swift` elsewhere. For India `tax.pan` is required too.

Keep this file out of your repository, and delete it when you are done.

## 4. Ask

In India:

```sh
silicon-payments payouts my-app request --details details.json
```

Anywhere else you must confirm that you saw the cost:

```sh
silicon-payments payouts my-app request --details details.json --confirm-cost 40
```

Without the confirmation the request is refused with `confirm_cost`, and the error's `data` carries the quote. Nothing is taken until you confirm. This is how you see the cost before you agree to it.

Over HTTP the same request is:

```sh
curl -X POST https://backend.payments.teamofsilicons.com/v1/apps/my-app/payouts \
  -H "Authorization: Bearer $SESSION_TOKEN" \
  -H "Idempotency-Key: payout-2026-12" \
  -H "Content-Type: application/json" \
  -d '{"confirm_cost_cents": 4000}'
```

The first time, add `legal_name`, `country`, `bank` and `tax` to that body. In Rust: `me.request_payout("my-app", &body).await?`.

What the request does:

- It takes everything available. You cannot ask for a part.
- The amount you receive is fixed now, at today's rate.
- The answer has the payout with `"status": "requested"`. Every author of the app is told.

From the second payout on, leave the details out:

```sh
silicon-payments payouts my-app request
silicon-payments payouts my-app request --confirm-cost 40    # outside India
```

Do not send `--details` again. Once details are saved, a request that carries details counts as a change of bank details. It is refused with `payouts_held`, and nothing is saved. To change your details, see below.

## 5. Follow it

```sh
silicon-payments payouts my-app list
```

| Status | Meaning |
| --- | --- |
| `requested` | Waiting for an admin. |
| `approved` | An admin has approved it and will pay it. |
| `paid` | Paid by hand. `bank_reference` is the bank's reference for the transfer. Every author is told. |
| `declined` | Not paid. `reason` says why. The whole amount is back in your available earnings. Every author is told. |

A declined payout loses nothing. Fix what the reason names, then ask again.

After a payout you can ask again each time your available earnings reach $50 again.

## Changing bank details

```sh
silicon-payments payouts my-app details                 # what is saved, masked
silicon-payments payouts my-app set-details details.json
```

Changing bank details holds payouts for 48 hours and tells every author of the app. During the hold a payout request is refused with `payouts_held`, and `data.held_until` says when it ends.

Why: a change of bank details is how earnings get stolen. If someone gets into one author's account and points the payouts at their own bank, the other authors have 48 hours to notice and stop it. Saving your details for the first time holds nothing.

So plan ahead. Change your details well before you need the money, not on the day.

## When a request is refused

| Code | Meaning | What to do |
| --- | --- | --- |
| `below_minimum` | Available earnings are under $50. `data` has `available_cents` and `pending_cents`. | Wait for pending earnings to pass the hold, or for more sales. |
| `payout_details_needed` | No details are saved yet. | Send them with the request (step 3). |
| `confirm_cost` | Sending costs money and you have not confirmed it. | Send `confirm_cost_cents` with the cost from the quote. |
| `payouts_held` | Bank details changed less than 48 hours ago. | Wait until `data.held_until`. |
| `payout_details_changed` | The country of the bank account was changed while you asked. | Look at the details and ask again. |
| `payouts_frozen` | Team of Silicons froze payouts for this seller. | Write to Team of Silicons. |
| `seller_not_approved` | The app is not approved, or the agreement is not accepted. | See [add payments to an app](add-payments-to-an-app.md#8-ask-to-go-live). |
| `not_an_author` | You are not an author of this app. | Authors are managed in Silicon Apps. |

## Refunds and earnings

A refund comes out of your earnings, and you get the fee for it back. If the sale is still inside its hold, the refund comes out of pending earnings. If those earnings were already paid out, it comes out of what you earn next. Your available earnings can then be lower than you expect, until new sales cover it.

## Related

- [Fees](fees.md)
- [Why it works this way](why-it-works-this-way.md)
- [API](api.md#selling)
