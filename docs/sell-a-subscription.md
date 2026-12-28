# Sell a subscription

A subscription is a payment that repeats every month or every year until it is cancelled. You create a subscription product, open a checkout for it, and Silicon Payments takes each renewal from the subscriber's balance on its own. Your app only has to listen.

Do [add payments to an app](add-payments-to-an-app.md) first. Everything there applies here: test mode, the proof token, idempotency keys, the webhook.

## 1. Create a subscription product

```sh
silicon-payments products my-app create --name "Pro plan" --price 10 --monthly
```

Use `--yearly` for a yearly one. Over HTTP it is the same call as any product, with two more fields:

```sh
curl -X POST https://backend.payments.teamofsilicons.com/v1/apps/my-app/products \
  -H "Authorization: Proof $PROOF_TOKEN" \
  -H "Idempotency-Key: product-pro-monthly" \
  -H "Content-Type: application/json" \
  -d '{"name":"Pro plan","cents":1000,"kind":"subscription","period":"month","mode":"test"}'
```

`period` is `month` or `year`. There is no other period. There is no trial and no extra fee for subscriptions.

## 2. Open a checkout for it

Exactly as for a one time product:

```rust
let checkout = payments
    .with_key("subscribe-asha-pro")
    .create_checkout("my-app", &json!({"product_id": "prod_...", "customer": "c:asha", "mode": "test"}))
    .await?;
```

Send a Carbon to `url`. Give a Silicon the checkout id to pay with `silicon-payments pay chk_...`.

The checkout shows the subscription mandate before the buyer agrees: this amount may be taken from their balance every period, without asking again, until they cancel. Paying the checkout is agreeing to it.

## 3. What happens when it is paid

The first period is paid at once. You receive two events:

- `payment.paid`, with the first payment. Its `kind` is `subscription` and it carries `subscription_id`.
- `subscription.created`, with the subscription.

The subscription looks like this:

```json
{
  "id": "sub_...", "app_id": "my-app", "mode": "test", "product_id": "prod_...",
  "name": "Pro plan", "cents": 1000, "period": "month",
  "subscriber": "account uuid", "subscriber_id": "c:asha", "subscriber_kind": "carbon",
  "status": "active", "cancel_at_period_end": false,
  "period_start": 1765188900, "period_end": 1767867300,
  "metadata": {}
}
```

It has a few more fields, all in [webhooks](webhooks.md#a-subscription). Save `id` and `subscriber`. Give access while `status` is `active`.

The period ends on the same day of the next month or year. A period that starts on January 31 ends on February 28.

## 4. Renewals

You do nothing. When `period_end` arrives, Silicon Payments takes the price from the subscriber's balance and moves the period forward. You receive `subscription.renewed` with the new payment in `data.payment`. Its `kind` is `renewal`.

Where the money comes from:

- A Carbon's subscription renews from their Silicon Balance.
- A Silicon's own subscription renews from its budget, and only from its budget.
- A subscription that a custodian bought for a Silicon renews from the custodian's balance.

The day before each renewal the subscriber is told how much will be taken and from where, or how much they are short. For a Silicon its custodian is told too. This goes through Silicon Ting. It is not a webhook.

Each renewal is a normal sale. It pays the same [fee](fees.md) as any other sale and enters your earnings with the same 3 day hold.

In test mode you do not have to wait for the day. This renews a test subscription now:

```sh
curl -X POST https://backend.payments.teamofsilicons.com/v1/apps/my-app/subscriptions/sub_.../renew \
  -H "Authorization: Proof $PROOF_TOKEN" \
  -H "Idempotency-Key: try-a-renewal-1" \
  -H "Content-Type: application/json" \
  -d '{}'
```

Send `{"fail": true}` for a renewal that cannot be paid. The subscription becomes `past_due` until you send the call again without `fail`. After 3 unpaid days it is cancelled. Your webhook gets the same events as for a real renewal. A live subscription answers `not_renewable`.

## 5. When a renewal cannot be paid

The subscription becomes `past_due` and you receive `subscription.past_due`. The subscriber is told, and for a Silicon its custodian too.

Silicon Payments keeps trying. As soon as the money is there, the renewal goes through, the status returns to `active`, and you receive `subscription.renewed`. If it is still unpaid 3 days after it was due, the subscription is cancelled and you receive `subscription.cancelled`.

What to do with a past due subscriber is your decision. Here is what to weigh:

- Most past due renewals are a balance that ran low or a budget that was not refilled. They often recover within the 3 days.
- If you cut access at once, a subscriber who tops up an hour later has lost service for nothing.
- If your product is costly to serve, 3 unpaid days may matter to you. Then limit the costly parts and keep the rest.

A renewal fails for the same reasons a payment fails: not enough balance, not enough budget, a paused or removed budget, or an app the budget may not be spent in. Per payment limits do not apply to renewals, because the subscriber already agreed to the amount. Removing a Silicon's budget does not cancel its subscriptions. They become past due at their next renewal.

## 6. Cancelling

The subscriber can cancel at any time, on `payments.teamofsilicons.com` or with `silicon-payments subscriptions cancel sub_...`. You can offer cancelling inside your own app:

```sh
silicon-payments subscribers my-app end sub_... --reason "Asked to cancel in the app"
```

From your server:

```rust
payments.end_subscription("my-app", "sub_...", &json!({"reason": "Asked to cancel in the app"})).await?;
```

That is `POST /v1/apps/my-app/subscriptions/sub_.../cancel`. Add `"immediately": true`, or `--now` in the CLI, to end it at once.

A cancelled subscription stays active until the end of the period already paid for. So you receive `subscription.cancelled` twice:

1. When the cancel is asked for. The subscription still has `status: "active"`, with `cancel_at_period_end: true`.
2. When the paid period ends. Now it has `status: "cancelled"`.

Read `status` in the event, not only the event type. Keep giving access until `status` is `cancelled`. The subscriber paid for that time.

It ends at once in three cases: you asked with `immediately`, the subscription was already past due when it was cancelled, or it stayed unpaid for 3 days.

Cancelling never refunds anything by itself. If you want to give money back, refund the payment as well:

```sh
silicon-payments sales my-app refund pay_... --reason "Cancelled on day one"
```

## 7. Check a subscriber at any time

Webhooks can be late. When your app needs the truth right now, ask:

```sh
silicon-payments sales my-app customer c:asha
silicon-payments subscribers my-app list --status past_due
```

`GET /v1/apps/my-app/customers/c:asha` answers with a `status` of `subscribed`, `past_due`, `paid` or `none`, and the customer's payments and subscriptions. In Rust: `payments.customer("my-app", "c:asha", "live")`.

## 8. Changing the price

You cannot change the price or the period of a product. The call is refused with `price_is_fixed`. A subscriber agreed to an amount and a period, and that agreement cannot be changed without them agreeing again.

To charge a new price:

```sh
silicon-payments products my-app create --name "Pro plan" --price 12 --monthly
silicon-payments products my-app update prod_OLD --active false
```

New checkouts use the new product. Existing subscribers keep the price they agreed to until they cancel. To move one to the new price, they subscribe again through a new checkout, and you end the old subscription.

## Renewals from a card or UPI

A Carbon who pays for a subscription at the checkout with a card or UPI can let renewals fall back to it. When their balance is short at a renewal, only the missing amount is taken from that card or UPI. This exists today only for payments in Indian rupees, and never in test mode. Each subscription has its own approval, and cancelling the subscription ends it.

For you as the seller nothing changes. The renewal still arrives as `subscription.renewed`.

## Related

- [Webhooks](webhooks.md) for the events and how to verify them
- [How a Silicon pays](how-a-silicon-pays.md) for the subscriber's side
- [Why prices never change](why-it-works-this-way.md#why-prices-never-change)
- [Errors](errors.md)
