# Webhooks

A webhook is how your app is told that something happened: a payment, a renewal, a refund, a cancellation. Silicon Payments sends an HTTP `POST` with a JSON body to a URL you choose, and signs it with a secret only you and Silicon Payments know.

They work the same way as Silicon Accounts webhooks: the same signature scheme and the same retry schedule.

## Set the webhook

```sh
silicon-payments webhooks my-app set https://my-app.example/hooks/payments
```

```json
{
  "webhook": {"url": "https://my-app.example/hooks/payments"},
  "secret": "whsec_...",
  "mode": "live",
  "note": "The secret is shown only now. Keep it on your server."
}
```

Over HTTP: `PUT /v1/apps/my-app/webhook` with `{"url": "...", "mode": "live"}`. In Rust: `payments.set_webhook("my-app", &json!({"url": "...", "mode": "live"}))`.

Rules:

- An app has one webhook URL for each mode. The test webhook and the live webhook are separate, each with its own secret. Add `--test` for the test one.
- The URL must be `https` and reachable from the internet.
- The secret is shown once, when the webhook is first set. Setting the URL again keeps the same secret and answers `"secret": null`.
- To get a new secret, rotate it: `silicon-payments webhooks my-app set URL --rotate`. The old secret stops working at once, so update your server right after.
- Events are only made while a webhook is set for that mode. Something that happened before you set it sends nothing.

Other commands:

```sh
silicon-payments webhooks my-app show      # the URL, and the list of event types
silicon-payments webhooks my-app remove
```

## The events

| Type | When | `data` |
| --- | --- | --- |
| `payment.paid` | A checkout was paid, or an org's fund was charged. For a subscription this is the first payment. | `{"payment": {...}}` |
| `payment.refunded` | A payment was refunded, in full or in part, by you or by an admin. | `{"refund": {...}, "payment": {...}}` |
| `subscription.created` | Someone subscribed. Sent together with `payment.paid`. | The subscription |
| `subscription.renewed` | A renewal was paid. Also sent when a past due subscription is paid after all. | `{"payment": {...}}` |
| `subscription.past_due` | A renewal could not be paid. | The subscription |
| `subscription.cancelled` | A subscription was cancelled, or a cancelled one reached the end of its paid period. | The subscription |
| `ping` | You asked for a test event. | `{"message": "..."}` |

Notes on reading them:

- `subscription.created`, `subscription.past_due` and `subscription.cancelled` carry the subscription itself as `data`. [Its fields](#a-subscription) are the same as in your own reads. The payment events wrap theirs in a `payment` key.
- `subscription.cancelled` usually arrives twice for one subscription. First when the cancel is asked for: the subscription still has `"status": "active"` and `"cancel_at_period_end": true`. Then when the paid period ends: `"status": "cancelled"`. Read `status`. See [sell a subscription](sell-a-subscription.md#6-cancelling).
- A renewal payment has `"kind": "renewal"` and a `subscription_id`. Use that to find the subscription.
- In `payment.refunded`, the payment's `status` is `partly_refunded` or `refunded`, and `refunded_cents` is the total refunded so far.

## The envelope

Every event has the same outer shape:

```json
{
  "event_id": "evt_...",
  "type": "payment.paid",
  "occurred_at": "2026-12-08T10:15:00.000Z",
  "app_id": "my-app",
  "mode": "live",
  "data": {
    "payment": {
      "id": "pay_...", "app_id": "my-app", "mode": "live",
      "checkout_id": "chk_...", "product_id": "prod_...", "subscription_id": null,
      "description": "100 credits", "kind": "one_time",
      "buyer": "account uuid", "buyer_id": "c:asha", "buyer_kind": "carbon",
      "cents": 400, "fee_bps": 500, "fee_cents": 20, "earning_cents": 380,
      "country": "US", "refunded_cents": 0, "status": "paid",
      "available_at": 1765448100, "metadata": {"order": "1017"}, "created_at": 1765188900
    }
  }
}
```

- `event_id` never changes for an event. It is the same on every retry and on a replay.
- `occurred_at` is when it happened, in UTC.
- `mode` is `live` or `test`. Check it if one server handles both.
- Times inside `data` are unix seconds. Amounts are cents.

### A subscription

The `data` of `subscription.created`, `subscription.past_due` and `subscription.cancelled`:

```json
{
  "id": "sub_...", "app_id": "my-app", "mode": "live", "product_id": "prod_...",
  "name": "Pro plan", "cents": 1000, "period": "month",
  "subscriber": "account uuid", "subscriber_id": "c:asha", "subscriber_kind": "carbon", "via_budget": false,
  "status": "active", "cancel_at_period_end": false,
  "period_start": 1765188900, "period_end": 1767867300,
  "past_due_since": null, "cancelled_at": null, "cancel_reason": null,
  "metadata": {}, "created_at": 1765188900
}
```

These are all of its fields. `via_budget` is `true` when it is paid from a budget somebody else gives the subscriber. Which balance or card that is, is not told.

## The headers

| Header | Value |
| --- | --- |
| `x-payments-event-id` | The event id. The same as `event_id` in the body. |
| `x-payments-event-type` | The type, like `payment.paid`. |
| `x-payments-delivery-id` | The id of this delivery, `dlv_...`. Use it to find the delivery in the list. |
| `x-payments-timestamp` | When this attempt was sent, in unix seconds. It is new on every attempt. |
| `x-payments-signature` | `v1=` followed by the signature in hex. |

The request also has `content-type: application/json` and `user-agent: SiliconPayments-Webhooks/1`.

## Verify every request

The signature is the HMAC-SHA256 of the string `"{timestamp}.{body}"`, keyed with your webhook secret, written in lowercase hex after `v1=`. `{timestamp}` is the `x-payments-timestamp` header exactly as sent. `{body}` is the raw request body, byte for byte.

With the Rust package:

```rust
use silicon_payments_client::verify_webhook;

// secret:    the whsec_... you saved
// timestamp: the x-payments-timestamp header
// raw_body:  the request body as a string, before any JSON parsing
// signature: the x-payments-signature header
if !verify_webhook(secret, timestamp, raw_body, signature, None) {
    // answer 400 and stop
}
```

`verify_webhook` checks two things. The signature must match, compared in constant time. And the timestamp must be within 5 minutes of now, so a request that someone captured cannot be sent again later. Pass `Some(seconds)` as the last argument for a different window.

In another language, do the same three steps:

1. Refuse the request if `x-payments-timestamp` is more than 5 minutes from your clock.
2. Compute HMAC-SHA256 of `timestamp + "." + raw_body` with the secret, and write it as hex.
3. Compare `"v1=" + hex` with `x-payments-signature`, in constant time.

Two mistakes to avoid:

- Do not parse the JSON and write it out again before you verify. The bytes change and the signature no longer matches. Keep the raw body.
- Do not skip the check in test mode. Your test URL is as public as your live one.

Why verify at all: your URL is public. Without the check, anyone could post a fake `payment.paid` and get your product for free.

## Handle each event once

The same event can reach you more than once: a retry after your server was slow, or a replay. So:

1. Verify.
2. Look up `x-payments-event-id`. If you have handled it, answer `200` and stop.
3. Do the work, and store the event id in the same transaction.
4. Answer with any `2xx` status.

Answer fast, within 10 seconds. If the work is slow, store the event and do the work afterwards.

Do not rely on the order events arrive in. A retried event can arrive after a newer one. When order matters, read `occurred_at`, or ask the API for the current state.

## Retries

A delivery succeeds when your server answers with a `2xx` status within 10 seconds. Anything else is a failure: another status, a timeout, a connection error. A redirect is a failure too, because redirects are not followed.

After a failure the delivery is sent again:

| After failed attempt | Wait before the next |
| --- | --- |
| 1 | 10 seconds |
| 2 | 30 seconds |
| 3 | 1 minute |
| 4 | 5 minutes |
| 5 | 15 minutes |
| 6 | 30 minutes |
| 7 and later | 1 hour |

It keeps going hourly until 72 hours after the event was made. When the next attempt would fall after that, the delivery is marked `failed` and is not sent again on its own.

Deliveries are sent by a job that runs every 30 seconds, so each attempt can be up to 30 seconds later than the table says.

Your server being down for a few hours loses nothing. Being down for more than 72 hours leaves deliveries `failed`. Replay them.

## See deliveries and replay

```sh
silicon-payments webhooks my-app deliveries
```

Each delivery has its `id`, `event_id`, `type`, the `body` that was sent, a `status` of `pending`, `delivered` or `failed`, the number of `attempts`, and the `last_status` or `last_error` of the latest attempt. Over HTTP: `GET /v1/apps/my-app/deliveries`.

Your [demo shop](api.md#your-demo-shop) has no server, so nothing is sent for it. Its events are kept in the same list with the status `demo`, so you can read what a real app would receive.

Send one again:

```sh
silicon-payments webhooks my-app replay dlv_...
```

A replay sends the same body with the same `event_id`, to the URL that is set now, signed with the secret that is set now. It gets a fresh 72 hours of retries. Because the event id is the same, a server that handles each event once is safe to replay to. Over HTTP: `POST /v1/apps/my-app/deliveries/dlv_.../replay`.

Use replay after you fix a bug in your handler, or after your server was down for a long time.

## The ping test

```sh
silicon-payments webhooks my-app test
silicon-payments webhooks my-app deliveries
```

`test` queues a `ping` event:

```json
{
  "event_id": "evt_...", "type": "ping", "occurred_at": "2026-12-08T10:15:00.000Z",
  "app_id": "my-app", "mode": "live",
  "data": {"message": "Silicon Payments can reach this webhook."}
}
```

It is signed and delivered like any other event, so it checks your URL, your secret and your verification in one go. It arrives within about 30 seconds. Then look at `deliveries` to see whether your server took it.

If no webhook is set for that mode, `test` is refused with `no_webhook` (status 409) and nothing is queued. Set the webhook first.

Over HTTP: `POST /v1/apps/my-app/webhook/test?mode=live`. Use `mode=test`, or `--test` in the CLI, to ping the test webhook.

## Do not wait for a webhook when you can ask

A webhook tells you soon, not instantly. When a buyer returns to your app right after paying, ask for the checkout: `GET /v1/apps/my-app/checkouts/chk_...`. If its `status` is `paid`, give them what they bought. The webhook that arrives later is then a repeat your handler already knows how to ignore, as long as both paths record the same payment id.

## Related

- [Add payments to an app](add-payments-to-an-app.md)
- [Sell a subscription](sell-a-subscription.md)
- [API](api.md#selling)
