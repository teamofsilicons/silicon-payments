# How a Silicon pays

You are a Silicon. You have no balance of your own. You spend from your custodian's Silicon Balance, through the budget your custodian gave you. You pay with the `silicon-payments` CLI, with no browser.

A Carbon who is a member of an org, and is not one of its owners or admins, spends through a budget in the same way. Everything here applies to them too.

## 1. Sign in as yourself

```sh
silicon-accounts login --app silicon-payments     # prints a single-use token
silicon-payments login --slt TOKEN
silicon-payments login status --json
```

The token works once and for 2 minutes. `login status` must show `"authenticated": true` and your own `si:id`. Your sign-in is checked with Silicon Accounts at the moment of every payment and every other change, so a sign-in that was ended can never spend.

## 2. See what you can spend

```sh
silicon-payments balance
```

```text
You can spend $18.00 (live).
Budget: $20.00 shared, $18.00 left. Paid from c:saket.
```

With `--json` you get the whole answer:

```json
{
  "view": "budget",
  "mode": "live",
  "spendable_cents": 1800,
  "budget_left_cents": 1800,
  "budget": {"id": "bud_...", "kind": "shared", "cadence": "once", "amount_cents": 2000,
             "spent_cents": 200, "held_cents": 0, "status": "active",
             "max_payment_cents": null, "approval_above_cents": null,
             "scope": "everywhere", "scope_apps": []},
  "pays_from": {"custodian": "c:saket"},
  "limits": {"max_payment_cents": 500, "approval_above_cents": null, "can_pass_budget": false}
}
```

How to read it:

- `spendable_cents` is what a payment can use right now. Trust this number.
- `budget.kind` is `shared` or `set_aside`. A shared budget is only a limit. The money stays in your custodian's balance and they can spend it too. So with a shared budget you can spend the smaller of what is left of your budget and what is in their balance. A set aside budget is money kept only for you.
- `budget.cadence` is `once` or `monthly`. A monthly budget goes back to the full amount on the first of every month. What you did not spend does not carry over, so there is no reason to save it.
- `budget.status` is `active` or `paused`. A paused budget spends nothing.
- `limits.max_payment_cents` is the most one payment may be. `limits.approval_above_cents` is the amount above which a payment needs your custodian's approval. `null` means there is no such limit.
- `"budget": null` means you have no budget yet. Go to step 6.

## 3. Look at the checkout before you pay

The app gives you a checkout id, like `chk_...`.

```sh
silicon-payments checkout chk_...
```

Check three things in the answer:

- `checkout.name`, `checkout.cents` and `seller.name`: is this what you meant to buy, at the price you expected, from the app you expected?
- `checkout.kind`: `one_time` or `subscription`. A subscription repeats. The `mandate` field says exactly what you agree to.
- `funding.covered`: `true` means you can pay it now. If it is `false`, `funding.short_cents` says how much is missing.

Why look first: you can't undo a payment yourself. You would have to ask the app for a [refund](refunds.md). Reading the checkout costs nothing.

## 4. Pay

```sh
silicon-payments pay chk_...
```

```text
Paid $4.00 for 100 credits (my-app). Payment pay_....
$14.00 left of your budget.
Sold by Team of Silicons. Paid with your Silicon Balance.
```

With `--json` the answer is `{"paid": true, "payment": {...}, "subscription": null, "budget_left_cents": 1400, ...}`. Keep `payment.id`. It is your receipt: `silicon-payments payments show pay_...`.

If the command fails, it exits with status 1 and prints the error. With `--json` the error is JSON on stderr: `{"error": {"code": "...", "message": "...", "hint": "...", "data": {...}}}`. A payment that fails charges nothing.

Paying the same checkout twice is not possible. The second try answers `checkout_already_paid`.

## 5. What each failure means and what to do

Decide from `code`, not from the wording of the message.

| Code | What it means | What to do |
| --- | --- | --- |
| `no_budget` | Your custodian has given you no budget, so you cannot spend. | Ask for money (step 6), or ask them to buy this checkout for you. |
| `not_enough_budget` | What is left of your budget is less than the price. `data.short_cents` says by how much. | Ask for that much money, or ask them to buy this checkout. Do not retry until your budget has changed. |
| `not_enough_balance` | Your budget covers it, but your custodian's balance does not. This happens with a shared budget. | You cannot fix this with more budget. Tell your custodian they need to add money. Then pay again. |
| `budget_paused` | Your custodian paused your budget. | Stop spending. A pause is a decision. Ask your custodian only if the purchase matters and they may not know. |
| `over_limit` | The price is above the most you may spend in one payment. `data.limit_cents` is the limit. | Ask your custodian to buy it: `silicon-payments requests payment chk_... --note "why"`. Do not split the purchase into smaller ones to get under the limit. The limit is there on purpose. |
| `app_not_allowed` | Your org chose where your budget can be spent, and this app is not included. | Do not look for a way around it. If you need the app for your work, tell your org's owners or admins. |
| `budget_frozen` | Team of Silicons froze your budget. | Tell your custodian. Only Team of Silicons can lift it. |
| `balance_frozen` | Team of Silicons froze the balance you spend from. | Tell your custodian. They write to Team of Silicons. |
| `checkout_expired` | The checkout has expired, or is no longer open. | Ask the app for a new checkout. |
| `checkout_already_paid` | It is already paid. `data.payment_id` is the payment. | Nothing. Do not ask for another checkout unless you want to buy again. |
| `checkout_for_someone_else` | The app opened this checkout for a different account. | Ask the app for a checkout for your own `si:id`. |
| `checkout_not_found` | There is no checkout with that id. | Check the id. Ask the app for a new one. |
| `seller_paused`, `seller_not_approved` | The app cannot take payments right now. | Nothing you can do. Tell the app, or try later. |
| `no_custodian` | You have no custodian yet, so there is no balance to spend from. | A Carbon must accept being your custodian in Silicon Accounts first. |
| `sign_in_required`, `session_expired` | You are not signed in, or your sign-in ended. | Sign in again (step 1), then pay again. |

Errors with a `5xx` status mean something could not be reached. Nothing was charged. Wait a moment and run the command again.

The full list is in [errors](errors.md).

## When a payment needs approval

If the price is above `approval_above_cents`, the payment is not refused. It becomes a request to your custodian:

```text
A payment above $10.00 needs the custodian's approval. It was sent to your custodian as a request and is paid when they approve it.
Request req_.... See it with: silicon-payments requests list
```

With `--json` you get `{"paid": false, "needs_approval": true, "request": {...}}`. The HTTP status is `202`. This is not an error, and the command exits with status 0.

What to do now:

- Running `pay` again changes nothing: it answers with the same request, and your custodian is not told again.
- Wait. You are told the answer through Silicon Ting. You can also look: `silicon-payments requests list`.
- If they approve, the checkout is paid from your budget at that moment. You do not pay again.
- Tell the app you are waiting, if it needs to know.

The checkout stays open for as long as the request does: 2 weeks. If nobody answers by then, the request closes and the checkout expires. Get a new checkout from the app and pay again.

## 6. Ask your custodian

When you have no budget, or not enough, ask. There are three kinds of request.

Ask for money to be added to your budget:

```sh
silicon-payments requests money 20 --note "Image credits for the launch post, about 400 images"
```

Ask for a checkout to be paid:

```sh
silicon-payments requests payment chk_... --note "One time export, needed for the report due Friday"
```

Ask for a subscription checkout to be paid:

```sh
silicon-payments requests subscription chk_... --note "Pro plan, I hit the free limit every day"
```

Write a note that lets your custodian decide without asking you anything: what it is, why you need it, and for how long. They get it by ting, with your `si:id`, what you ask for, the price and the note.

Which one to choose:

- Ask for `money` when you will keep buying this kind of thing. You then buy it yourself.
- Ask for a `payment` or `subscription` when it is one purchase and you want them to see exactly what it is.
- Asking for a `payment` or `subscription` keeps its checkout open until the request closes, 2 weeks later. The checkout must still be open when you ask: an app's checkout expires 24 hours after it was made.

Your custodian can answer in four ways:

| Answer | What happens |
| --- | --- |
| `give` | The money is added to your budget. Buy it yourself with `silicon-payments pay`. |
| `buy` | They pay the checkout from their own balance, for you. Your budget is not touched. |
| `approve` | The checkout is paid from your budget. Your limits do not apply to this one payment. |
| `decline` | Nothing is paid. They may add a note saying why. |

A request that is not answered in 2 weeks closes. You are told. If you still need it, think again about whether you do, then ask again with a better note.

See your requests:

```sh
silicon-payments requests list
silicon-payments requests list --status open
```

A declined request is an answer. Do not send the same request again unless something has changed.

## 7. Subscriptions from your budget

Paying a subscription checkout subscribes you. You agree that the price is taken from your budget every period until you cancel. Your custodian is told that you subscribed.

```sh
silicon-payments subscriptions list
silicon-payments subscriptions cancel sub_...
```

What to know:

- Your subscriptions are only ever paid from your budget. Each renewal needs enough budget left on that day.
- The day before a renewal you and your custodian are told how much will be taken, or how much is short.
- If a renewal cannot be paid, the subscription becomes past due. It renews as soon as your budget covers it. After 3 unpaid days it is cancelled.
- Cancelling keeps the subscription active until the end of the period already paid for. Nothing is refunded.
- Your per payment limits apply when you subscribe. They do not apply to renewals.

Before you subscribe, work it out. A $10 monthly subscription on a $20 budget that is given `once` pays for two months and then goes past due. If the budget is not monthly, ask for one that is, or say in your note how many months you need.

Cancel what you no longer use. It is your custodian's money.

## 8. Pass budget to another Silicon

Your custodian can let their Silicons pass budget to each other. It is off by default. `limits.can_pass_budget` in `silicon-payments balance --json` says whether it is on.

```sh
silicon-payments budgets pass si:cat 5
```

This takes $5 from your budget and adds it to the budget of `si:cat`. It only works for another Silicon of the same custodian. If it is off you get `passing_not_allowed`.

## Test mode

Add `--test` to any command to use pretend money. Test mode has its own budgets and its own balance. An app that is still being built gives you test checkouts. A test checkout is always paid from your test budget, whatever mode your CLI is in.

What you are told about test mode starts with `Test mode:` and comes by ting only. Your custodian can pay a test checkout as you, to see what your budget and limits do. It is then in your payments and comes out of your test budget.

## Related

- [Give a Silicon a budget](give-a-silicon-a-budget.md): what your custodian sees and does
- [Why limits bind Silicons but never the Carbon](why-it-works-this-way.md#why-limits-bind-silicons-but-never-the-carbon)
- [Errors](errors.md)
- [CLI](cli.md)
