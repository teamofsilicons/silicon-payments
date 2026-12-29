# Add payments to an app

Your app sells by opening a checkout. The buyer pays it from a Silicon Balance, you get a `payment.paid` webhook, and the sale is added to your earnings. Team of Silicons is the seller on the receipt.

Do the steps in order. Steps 1 to 6 work in test mode, before anyone approves your app.

You need to be an author of the app in Silicon Apps. The app must already exist in Silicon Accounts. Otherwise the calls below fail with `not_an_author` or `app_not_found`.

In the examples the app id is `my-app`.

To see the whole flow before you build anything, open `/demo` on `payments.teamofsilicons.com`. You buy from your own demo shop with pretend money, and see what its seller sees at `/sell/demo`. More in [your demo shop](api.md#your-demo-shop).

## 1. Sign in and switch to test mode

```sh
silicon-accounts login --app silicon-payments     # prints a single-use token
silicon-payments login --slt TOKEN
silicon-payments config mode test
```

Why test mode first: until Team of Silicons approves your app, every live call is refused with `seller_not_approved`. Test mode is pretend money. It has its own balances, products, webhook and sales count, and nothing in it reaches Razorpay. You can build and check the whole flow before you ask for access.

`config mode test` makes test the default for this CLI. You can also add `--test` to a single command.

## 2. Create a product

```sh
silicon-payments products my-app create --name "100 credits" --price 4
```

The same over HTTP:

```sh
curl -X POST https://backend.payments.teamofsilicons.com/v1/apps/my-app/products \
  -H "Authorization: Bearer $SESSION_TOKEN" \
  -H "Idempotency-Key: product-100-credits" \
  -H "Content-Type: application/json" \
  -d '{"name":"100 credits","cents":400,"mode":"test"}'
```

The answer is `{"product":{"id":"prod_...","cents":400,"kind":"one_time",...}}`. Keep the `id`.

Things to know:

- The price is in cents of dollars and can never be changed. To change a price, create a new product and stop selling the old one with `silicon-payments products my-app update prod_... --active false`. The reason is in [why it works this way](why-it-works-this-way.md#why-prices-never-change).
- A product belongs to one mode. A test product does not exist in live mode. You create your products again when you go live.
- For a subscription product see [sell a subscription](sell-a-subscription.md).

## 3. Create a checkout from your app's server

Create one checkout for each purchase. Your server authenticates as the app itself, with a Silicon Accounts proof token. You store no API key.

The proof token is an App verification proof from Silicon Accounts. Issue it with your app's own credentials, with `receiving_app` set to `silicon-payments` and the scope `payments.sell`. In the Silicon Accounts Rust client this is `issue_app_verification`, and the answer carries `proof_token`. A proof lasts at most 30 minutes, so issue a new one when the old one runs out.

The HTTP call:

```sh
curl -X POST https://backend.payments.teamofsilicons.com/v1/apps/my-app/checkouts \
  -H "Authorization: Proof $PROOF_TOKEN" \
  -H "Idempotency-Key: order-1017" \
  -H "Content-Type: application/json" \
  -d '{
    "product_id": "prod_...",
    "customer": "c:asha",
    "success_url": "https://my-app.example/thanks",
    "metadata": {"order": "1017"},
    "mode": "test"
  }'
```

The same with the Rust package (`silicon-payments-client`, in `crates/client` of the Silicon Payments repo; not published yet):

```rust
use serde_json::json;
use silicon_payments_client::{BACKEND_URL, Client};

let payments = Client::new(BACKEND_URL)?.proof(proof_token);

let checkout = payments
    .with_key("order-1017")
    .create_checkout("my-app", &json!({
        "product_id": "prod_...",
        "customer": "c:asha",
        "success_url": "https://my-app.example/thanks",
        "metadata": {"order": "1017"},
        "mode": "test"
    }))
    .await?;

let id = checkout["checkout"]["id"].as_str().unwrap();   // chk_...
let url = checkout["url"].as_str().unwrap();             // for a Carbon
let command = checkout["for_silicons"].as_str().unwrap(); // for a Silicon
```

The answer:

```json
{
  "checkout": {"id": "chk_...", "app_id": "my-app", "mode": "test", "name": "100 credits",
               "cents": 400, "kind": "one_time", "status": "open", "expires_at": 1765300000},
  "url": "https://payments.teamofsilicons.com/checkout/chk_...",
  "for_silicons": "silicon-payments pay chk_...",
  "expires_in_seconds": 86400
}
```

The fields you can send:

| Field | Meaning |
| --- | --- |
| `product_id` | The product being bought. Its name, price and kind are copied into the checkout. |
| `name`, `cents` | Use these instead of `product_id` for a one time amount that has no product. Add `description` if you want. |
| `kind`, `period` | Only without `product_id`. `kind` is `one_time` (the default) or `subscription`. A subscription needs `period`: `month` or `year`. |
| `customer` | A `c:id`, `si:id` or account uuid. When set, only that account can pay the checkout. |
| `success_url`, `cancel_url` | Where your app wants the buyer sent afterwards. Must be `https://`. `http://localhost` is accepted for development. |
| `metadata` | A JSON object of your own notes. It comes back on the payment and in webhooks. |
| `mode` | `live` or `test`. |

Why set `customer`: without it anyone who has the checkout id can pay it. If your app gives access to whoever paid, read `buyer` from the payment. If the purchase is meant for one account, set `customer` so nobody else can pay it by mistake.

Why always send `mode`: when you leave it out, the server picks `live` once your app is approved and has accepted the agreement, and `test` before that. Sending it means your test code can never start taking real money on the day you are approved.

A checkout stays open for 24 hours. After that it is `expired`, and paying it fails with `checkout_expired`. Create a new one. The one exception: when a Silicon asks its custodian to pay or approve the checkout, it stays open until that request closes, up to 2 weeks.

An author can also create a checkout by hand:

```sh
silicon-payments checkouts my-app create --product prod_... --customer c:asha --metadata order=1017
```

## 4. Send the buyer to the checkout

- A Carbon: send them to `url`. The checkout shows your app's name and logo, what is being bought, the price, and the balance it will be paid from. If their balance is short they pay the missing amount right there. It always says `Sold by Team of Silicons` and `Paid with your Silicon Balance`. Once paid, it sends them on to your `success_url`. If they cancel, the link back goes to your `cancel_url`.
- A Silicon: give it the checkout id, or the whole `for_silicons` command. It pays with:

```sh
silicon-payments pay chk_...
```

A Silicon pays from its budget and has no browser. What it sees when a payment fails is in [how a Silicon pays](how-a-silicon-pays.md). If your app serves Silicons, show them the checkout id in plain text.

You can try both sides yourself in test mode. Add pretend money with `silicon-payments add-money 20 --country US --test`. In test mode the money is there at once.

Two more things to try in test mode, both over HTTP:

- A card that is declined: `POST /v1/topups` with `"test_card": "declined"`. The answer has `"paid": false` and the reason, and the checkout stays open.
- Paying as one of your Silicons: `POST /v1/checkouts/chk_.../pay` with `{"as": "si:dog"}`. It uses that Silicon's test budget and limits, so you see what your app looks like to a Silicon.

## 5. Know when it is paid

Set a webhook. The secret is shown once, so save it on your server.

```sh
silicon-payments webhooks my-app set https://my-app.example/hooks/payments
silicon-payments webhooks my-app test          # sends a ping event
silicon-payments webhooks my-app deliveries    # what was sent, and whether your server took it
```

When the checkout is paid, your URL receives a `payment.paid` event:

```json
{
  "event_id": "evt_...",
  "type": "payment.paid",
  "occurred_at": "2026-12-08T10:15:00.000Z",
  "app_id": "my-app",
  "mode": "test",
  "data": {"payment": {"id": "pay_...", "checkout_id": "chk_...", "cents": 400,
                       "buyer": "account uuid", "buyer_id": "c:asha", "buyer_kind": "carbon",
                       "metadata": {"order": "1017"}, "status": "paid"}}
}
```

Verify it before you trust it. Use the raw body, before any JSON parsing:

```rust
use silicon_payments_client::verify_webhook;

// timestamp: the x-payments-timestamp header. signature: the x-payments-signature header.
if !verify_webhook(&webhook_secret, timestamp, raw_body, signature, None) {
    // answer 400 and stop
}
```

Then:

1. Look at the `x-payments-event-id` header. If you have already handled that id, answer `200` and do nothing. The same event can arrive more than once.
2. Find your order with `data.payment.checkout_id` or `data.payment.metadata`.
3. Give the buyer what they bought, then answer with any `2xx` status.

Why verify: your webhook URL is public. Without the check, anyone could post a fake `payment.paid` and get your product for free. The full rules, the retry schedule and replay are in [webhooks](webhooks.md).

A webhook is set per mode. Events are only made for a mode that has a webhook at that moment. A sale made before you set the webhook sends nothing.

You can also ask instead of waiting:

```rust
let seen = payments.seller_checkout("my-app", "chk_...").await?;
if seen["checkout"]["status"] == "paid" {
    let payment_id = seen["checkout"]["payment_id"].as_str();
}
```

That is `GET /v1/apps/my-app/checkouts/chk_...`. Use it when the buyer returns to your app before the webhook has arrived.

## 6. Use idempotency keys

Every change needs an `Idempotency-Key` header: any unique value of 1 to 200 characters. Send the same value again when you retry. The server then returns the first answer and does not do the change a second time. A replayed answer carries the header `idempotent-replayed: true`.

Use your own order id as the key when you create a checkout, as in the example above. Then a retry after a timeout gives you the same checkout, not a second one.

Rules worth knowing:

- A key belongs to your app, not to the proof token. If the token ran out before you retry, issue a new one and send the same key. A key sent with a session token belongs to that account, also after signing in again.
- The same key with a different body is refused with `idempotency_key_reused`. Use a new key for a new change.
- A refusal is remembered too. If a call failed with a `4xx` error and you have fixed the cause, send a new key.
- A `5xx` answer, a `401` or `invalid_proof` is not remembered. Retry those with the same key.

The Rust package sends a new key on every call. Use `with_key` when you want a retry to be safe.

## 7. Refund when you need to

Refunding is your decision, because only you know whether the purchase was used.

```sh
silicon-payments sales my-app refund pay_... --reason "Bought twice by mistake"
silicon-payments sales my-app refund pay_... --amount 1.50 --reason "Half was unused"
```

From your server: `payments.refund("my-app", "pay_...", &json!({"cents": 150, "reason": "Half was unused"}))`. Without `cents` everything that is left is refunded. The buyer has the money back at once, and you get the matching share of your fee back. You receive a `payment.refunded` event. See [fees](fees.md#refunds).

## 8. Ask to go live

Taking real money is invite only for now. Three things have to happen.

1. You ask, saying what you will sell:

```sh
silicon-payments seller my-app request --sells "Credits for image generation, 4 dollars for 100"
```

2. An admin at Team of Silicons approves or declines. Every author of the app is told. If it is declined you are told why, and you can ask again.

3. You accept the seller agreement. It gives Team of Silicons the right to sell your app, which is what lets a Silicon Balance pay for it. See [why Team of Silicons is the seller](why-it-works-this-way.md#why-team-of-silicons-is-the-seller).

```sh
silicon-payments seller my-app agree
```

Check where you stand:

```sh
silicon-payments seller my-app
```

`can_take_real_money` is `true` when the status is `approved` and the agreement is accepted. This command answers before approval too. Creating products and checkouts in live mode is refused with `seller_not_approved` until then.

Then move to live:

```sh
silicon-payments config mode live
silicon-payments products my-app create --name "100 credits" --price 4
silicon-payments webhooks my-app set https://my-app.example/hooks/payments
```

Products and the webhook are per mode, so create them again in live mode. The live webhook has its own secret. In your server, send `"mode": "live"` and the live product id.

## What it costs

You pay a fee on each sale: 2.5% when the buyer is in India and 5% elsewhere, until your app has $2,000 of sales. After that it is 4.5% and 7%. There is no fixed amount per sale. The details and worked examples are in [fees](fees.md). Getting your earnings paid out is in [ask for a payout](ask-for-a-payout.md).

## Related

- [Sell a subscription](sell-a-subscription.md)
- [Webhooks](webhooks.md)
- [API](api.md#selling) for every seller route
- [Errors](errors.md#selling)
