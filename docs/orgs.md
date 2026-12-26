# Orgs

An org has its own Silicon Balance. Its owners and admins manage it, signed in with their work account. Members of the org, both Carbons and Silicons, spend from the org's balance through budgets. A work account spends only from its org's balance, never from the member's personal balance.

Which org an account belongs to, and who its owners and admins are, comes from Silicon Organizations. Silicon Payments asks on every call.

Who can do what:

| Account | What it does |
| --- | --- |
| An owner or admin of the org | Manages the org's balance. Spends from it directly, with no budget and no limits. |
| Any other member, Carbon or Silicon | Spends through the budget the org gives it. Works exactly like a Silicon with a custodian: see [how a Silicon pays](how-a-silicon-pays.md). |

For a Silicon the org created, the org is the custodian. Its requests go to the org's owners and admins.

Everything below is done by an owner or admin. A Carbon member who is not one gets `org_admin_only`. A Silicon gets `carbon_only`.

## The org's balance

```sh
silicon-payments balance
silicon-payments add-money 500 --country IN
silicon-payments history
```

`balance` shows the org's balance, not your own, when you are signed in with your work account. `add-money` gives a link to finish in a browser, because adding money needs a bank or a card. What a top-up costs is in [fees](fees.md#what-a-buyer-pays-when-adding-money).

## GSTIN

An Indian org can save its GSTIN. It then shows on the invoice of each top-up, together with ours. The invoice is the page of a paid top-up: `https://payments.teamofsilicons.com/add-money/top_...`.

```sh
silicon-payments org gstin 29ABCDE1234F1Z5
```

A GSTIN is 15 letters and digits. Anything else is refused with `invalid_input`. Over HTTP: `PUT /v1/org/gstin` with `{"gstin": "29ABCDE1234F1Z5"}`. It is saved on the org's live balance and returned as `gstin` by `silicon-payments balance --json`.

## Budgets for members

An org gives budgets to its members exactly like a Carbon does for their Silicons. Everything in [give a Silicon a budget](give-a-silicon-a-budget.md) applies: shared or set aside, once or monthly, limits, pause, take back, remove, requests.

```sh
silicon-payments org members
silicon-payments budgets give c:asha 100 --monthly
silicon-payments budgets give si:helper 50 --set-aside --approval-above 10
silicon-payments budgets list
```

The holder must be a member of the org. Otherwise the call is refused with `not_a_member`.

Limits for every member at once:

```sh
silicon-payments budgets limits --max-payment 50 --approval-above 20
```

## Where a budget can be spent

An org can choose where a member's budget works. There are three scopes.

| Scope | Meaning | CLI |
| --- | --- | --- |
| `everywhere` | The budget works in every app. This is the default. | no flag |
| `only` | The budget works only in the listed apps. | `--only write,sheets` |
| `except` | The budget works everywhere except the listed apps. | `--except games` |

```sh
silicon-payments budgets give c:asha 100 --monthly --only write,sheets
silicon-payments budgets give si:helper 50 --except games
```

The apps are app ids, separated by commas. A payment in an app the budget does not allow is refused with `app_not_allowed`. The same check runs on every renewal, so narrowing a scope makes a subscription in a now excluded app go past due at its next renewal.

To go back to everywhere, send the scope over HTTP or with the Rust package:

```sh
curl -X PUT https://backend.payments.teamofsilicons.com/v1/budgets/c:asha \
  -H "Authorization: Bearer $SESSION_TOKEN" \
  -H "Idempotency-Key: asha-scope-everywhere" \
  -H "Content-Type: application/json" \
  -d '{"scope":"everywhere","scope_apps":[]}'
```

The fields are `scope` and `scope_apps`. Only an org can set a scope. A Carbon who tries it for their own Silicon gets `invalid_input`.

How to choose:

- Use `only` when a member has one job and you know the apps it needs. New apps are closed until you add them. That is safe, and it means the member has to ask.
- Use `except` when members should be free and there are a few apps the org does not pay for.
- Leave it at `everywhere` when the budget amount is the only control you need.

## Give money to an app

For apps that support orgs, the org can give money to that one app. The money can only be spent in that app, and the app decides how the org's members use it.

```sh
silicon-payments org fund my-app 200
silicon-payments org take-back my-app
```

`org fund` moves $200 out of what the org can spend and keeps it for `my-app`. It needs that much in the balance, or it is refused with `not_enough_balance`. `silicon-payments balance` shows it on its own line. Funding the same app again adds to what is there.

`org take-back` returns everything the app has not used to the org's balance.

When to use it instead of budgets: when the app meters usage across the whole org, such as seats or shared credits, and a budget for each member would not match how the app charges. The app then charges the fund as members use it. Each charge is an ordinary sale, with a receipt, and it shows in the org's spending.

Over HTTP: `POST /v1/org/app-funds` with `app_id` and `cents`, and `POST /v1/org/app-funds/{app_id}/take-back`.

### For app authors: charge an org's fund

Your app sees which orgs have given it money, and charges a fund when a member uses something:

```sh
silicon-payments org-funds my-app list
silicon-payments org-funds my-app charge org_123 2.50 --description "40 exports in November" --member c:asha
```

From your server:

```rust
payments.with_key("org_123-2026-11-exports").charge_org_fund("my-app", "org_123", &json!({
    "cents": 250,
    "description": "40 exports in November",
    "member": "c:asha"
})).await?;
```

`member` is optional and names who used it. If the fund is short, the charge is refused with `not_enough_app_fund` and nothing is taken. Each charge pays the usual [fee](fees.md), enters your earnings, and sends a `payment.paid` event whose payment has `"kind": "org_fund"`.

## See what was spent

```sh
silicon-payments org spending
silicon-payments org spending --days 90
```

The answer has three lists for the period, 30 days unless you say otherwise:

- `by_member`: what each member spent, with their `c:id` or `si:id`.
- `by_app`: what was spent in each app. `key` is its app id and `label` its name.
- `by_day`: what was spent on each day.

Each row has `cents`, with refunds already taken off, and the number of `payments`. Over HTTP: `GET /v1/org/spending?days=90`.

For every single entry, with who did it and when, use `silicon-payments history` and `silicon-payments payments list`.

## Requests from members

A member with no budget, or not enough, asks the org. The org's owners and admins are told by ting, and any of them can answer:

```sh
silicon-payments requests list --status open
silicon-payments requests answer req_... give
```

The four answers are in [give a Silicon a budget](give-a-silicon-a-budget.md#answer-requests). An owner or admin is told once they have signed in to Silicon Payments at least once with their work account.

## Related

- [Give a Silicon a budget](give-a-silicon-a-budget.md)
- [How a Silicon pays](how-a-silicon-pays.md)
- [API](api.md#orgs)
- [Errors](errors.md#orgs)
