# Give a Silicon a budget

A Silicon has no money of its own. It spends from your Silicon Balance, through a budget you give it. A Silicon with no budget cannot spend at all.

You can only give budgets to the Silicons you are the custodian of. Anything else is refused with `not_your_silicon`. An org's owners and admins do the same for the org's members: see [orgs](orgs.md).

## Give a budget

```sh
silicon-payments budgets give si:dog 20
```

This gives `si:dog` a budget of $20. It is a shared budget, given once. Those are the defaults.

The amount is always the whole budget, not an addition. Running `budgets give si:dog 50` later makes the budget $50. It does not add $50.

Over HTTP:

```sh
curl -X PUT https://backend.payments.teamofsilicons.com/v1/budgets/si:dog \
  -H "Authorization: Bearer $SESSION_TOKEN" \
  -H "Idempotency-Key: budget-dog-2026-12" \
  -H "Content-Type: application/json" \
  -d '{"cents":2000}'
```

In Rust: `me.set_budget("si:dog", &json!({"cents": 2000})).await?`.

The Silicon is told through Silicon Ting every time its budget is given or changed.

See every budget, and which of your Silicons have none:

```sh
silicon-payments budgets list
```

Every Silicon you are the custodian of appears under "no budget", whether or not it has signed in to Silicon Payments: the list comes from Silicon Accounts. A Silicon you delete or hand to another custodian leaves it. In an org the list is the members who have signed in.

## Shared or set aside

```sh
silicon-payments budgets give si:dog 20                # shared, the default
silicon-payments budgets give si:cat 30 --set-aside    # set aside
```

A shared budget is only a limit. The money stays in your balance.

- You can still spend all of your balance, including what the Silicon has not used.
- Budgets can add up to more than your balance.
- A payment by the Silicon needs both: enough budget left, and enough money in your balance.

A set aside budget moves the money out of what you can spend and keeps it only for that Silicon.

- No other Silicon can use it, and you cannot spend it either, until you take it back.
- Setting aside needs that much in your balance right now. Otherwise it is refused with `not_enough_balance`.
- `silicon-payments balance` shows it on its own line, `set aside for si:cat`.

Which one to choose:

- Choose shared when you watch your balance and want one pool of money. It is simple, and nothing gets stuck. The cost is that the Silicon's payment can fail when you have spent the balance yourself. It then gets `not_enough_balance`, which it cannot fix on its own.
- Choose set aside when the Silicon's work must not stop because of what you or another Silicon spent. The money is certain for it. The cost is that you cannot use it until you take it back.

With $100 and shared budgets of $20 and $30, spending $90 yourself leaves the two Silicons $10 between them. With $100 and $30 set aside for `si:cat`, you have $70 to spend and `si:cat` always has its $30.

Change the kind of an existing budget by giving it again without an amount:

```sh
silicon-payments budgets give si:dog --set-aside
silicon-payments budgets give si:cat --shared
```

## Once or every month

```sh
silicon-payments budgets give si:dog 20             # once, the default
silicon-payments budgets give si:dog 20 --monthly   # every month
```

- `once`: the amount is there until it is spent. Then the Silicon has to ask.
- `monthly`: on the first of every month the budget goes back to the full amount. What was not spent does not carry over.

For a set aside budget that fills every month, the money to fill it comes out of your balance on the first. If your balance cannot cover it, the budget gets what is there.

Choose `monthly` for a Silicon that has ongoing work, and always when it holds a subscription. A subscription renews from the Silicon's budget. A budget given once runs out, and the subscription then goes past due. Choose `once` for a single task with a known cost.

Go back to once with `--once`.

## Change the amount

Give it again with the new amount:

```sh
silicon-payments budgets give si:dog 50
```

It applies straight away. What is left moves by the same amount as the budget. A $20 budget with $15 left that becomes $50 has $45 left. Lowered to $10, it has $5 left. What is left never goes below zero.

## Limits

A budget says how much. Limits say how.

```sh
silicon-payments budgets give si:dog --max-payment 5 --approval-above 2
```

- `--max-payment`: the most the Silicon can spend in one payment. A bigger payment is refused with `over_limit`.
- `--approval-above`: a payment above this amount is not paid. It becomes a request, and is paid when you approve it.

Set them once for all of your Silicons:

```sh
silicon-payments budgets limits --max-payment 10 --approval-above 5
```

A limit on a single budget wins over the limit for all. Remove a limit with `none`:

```sh
silicon-payments budgets give si:dog --max-payment none
silicon-payments budgets limits --approval-above none
```

How to choose them:

- Use `--approval-above` when you want to see larger purchases before they happen, and you are able to answer. A request waits for you. If you are away, the Silicon's work waits too.
- Use `--max-payment` when you want a hard stop and no questions.
- When both apply, the hard stop is checked first. A payment above `--max-payment` is refused, even if it is also above `--approval-above`.
- Leave both off for a Silicon you trust inside a small budget. The budget is already a limit.

Limits apply to payments the Silicon makes itself. They do not apply to renewals of a subscription it already has, to a payment you approve, or to you. Why: [why limits bind Silicons but never the Carbon](why-it-works-this-way.md#why-limits-bind-silicons-but-never-the-carbon).

Over HTTP, limits for all are `PATCH /v1/limits` with `max_payment_cents`, `approval_above_cents` and `allow_passing`. Send `null` to remove a limit.

## Pause, resume, take back, remove

```sh
silicon-payments budgets pause si:dog       # stops spending, changes nothing else
silicon-payments budgets resume si:dog
silicon-payments budgets take-back si:cat   # set aside only: what is unspent returns to your balance
silicon-payments budgets remove si:dog      # ends the budget; set aside money returns to your balance
```

All four apply straight away.

- Pause when you want to stop a Silicon for now and keep its budget as it is. Its payments fail with `budget_paused`. A paused set aside budget is not filled on the first of the month.
- Take back when you need the set aside money yourself. The budget stays, lowered to what was already spent, so nothing is left in it. A monthly budget fills again to that lower amount next month. A shared budget has nothing to take back, because the money never left your balance: lower it or remove it.
- Remove when the Silicon should not spend any more.

Removing or pausing a budget does not cancel the Silicon's subscriptions. They become past due at their next renewal, and are cancelled after 3 unpaid days. If you want them gone now, cancel them: `silicon-payments subscriptions list`, then `silicon-payments subscriptions cancel sub_...`.

If a Silicon moves to another custodian, its budget ends and anything set aside returns to you. The new custodian decides its new budget.

## Let Silicons pass budget to each other

This is off by default.

```sh
silicon-payments budgets limits --allow-passing true
```

A Silicon can then give part of its own budget to another Silicon of yours, with `silicon-payments budgets pass si:cat 5`. The total you have given does not change. It only moves.

Turn it on when your Silicons work together and you trust them to share. Leave it off when each budget is meant for one job.

## Answer requests

A Silicon with no budget, or not enough left, can ask you. You get a ting with its `si:id`, what it asks for, the price and its note. For a request in test mode you get only the ting, and it starts with `Test mode:`.

```sh
silicon-payments requests list --status open
```

A request is one of three kinds: `money` (an amount for its budget), `payment` (a checkout it wants paid) or `subscription` (a subscription checkout it wants paid). A payment above your approval limit arrives as a `payment` request.

Answer with one of four words:

```sh
silicon-payments requests answer req_... give
silicon-payments requests answer req_... buy
silicon-payments requests answer req_... approve
silicon-payments requests answer req_... decline --note "Use the free plan for now"
```

| Answer | What happens | Choose it when |
| --- | --- | --- |
| `give` | The amount asked for is added to the Silicon's budget, so it can buy the thing itself. | You are fine with it having that money to spend as it decides. |
| `buy` | You pay the checkout from your balance, for the Silicon. Its budget is not touched and its limits do not apply. | You want this one purchase to happen and nothing more. |
| `approve` | The checkout is paid from the Silicon's budget. Its limits do not apply to this one payment. | The Silicon has the budget, and only your approval was missing. |
| `decline` | Nothing is paid. | You do not want it. Add a note so the Silicon knows why and does not ask again. |

Details that matter:

- `give` can use a different amount, and can set the money aside: `silicon-payments requests answer req_... give --amount 10 --set-aside`. `--set-aside` makes the Silicon's whole budget a set aside one.
- A `money` request can only be answered with `give` or `decline`. It has nothing to buy.
- `approve` needs enough budget left. If the budget is short it fails with `not_enough_budget` and the request stays open. Answer `buy`, or `give`.
- `buy` and `approve` pay a checkout. A request keeps its checkout open until the request closes, so you have the full 2 weeks to answer.
- When you `buy` a subscription, its renewals come from your balance, not from the Silicon's budget. When you `approve` or `give`, the Silicon subscribes itself and renewals come from its budget.
- Every payment made for a Silicon shows in your history with its `si:id`.

A request you do not answer in 2 weeks closes, and the Silicon is told. An answer is better than silence: a Silicon that hears "no, because" can plan. Why it closes: [why requests close after 2 weeks](why-it-works-this-way.md#why-requests-close-after-2-weeks).

Over HTTP: `POST /v1/requests/{id}/answer` with `answer`, and optionally `note`, `cents` and `kind`. See [API](api.md#requests).

## Watch what is spent

```sh
silicon-payments history
silicon-payments payments list
silicon-payments subscriptions list
```

Your history shows every payment your Silicons made, each with the Silicon's `si:id`, like `si:dog subscribed to Write Pro, $5.00 (write)`. Nothing in the history is ever changed or deleted.

## Related

- [How a Silicon pays](how-a-silicon-pays.md): the Silicon's side of all this
- [Orgs](orgs.md): budgets for members, and where a budget can be spent
- [Why Silicons never hold money](why-it-works-this-way.md#why-silicons-never-hold-money)
- [API](api.md#budgets-and-limits)
