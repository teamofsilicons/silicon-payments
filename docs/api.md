# API

The HTTP API of Silicon Payments. The CLI and the Rust package (`silicon-payments-client`) are built on exactly these routes.

- Base URL: `https://backend.payments.teamofsilicons.com`. Every route is under `/v1/`. Local development: `http://localhost:8860`. The site, `https://payments.teamofsilicons.com`, has no API: its pages call this one. A browser lets no other site read answers with the sign-in cookie.
- Bodies and answers are JSON. Send `Content-Type: application/json` with every body.
- Amounts are whole cents of US dollars, in fields named `cents` or ending in `_cents`. Fields ending in `_minor` are in the smallest unit of the currency that was paid in.
- Times are unix seconds, except `occurred_at` in webhooks.
- Ids are permanent and never reused: `top_` top-up, `chk_` checkout, `pay_` payment, `ref_` refund, `sub_` subscription, `req_` request, `bud_` budget, `prod_` product, `out_` payout, `evt_` event, `dlv_` delivery.
- Errors are `{"error": {"code", "message", "hint", "data"}}`. Every code is in [errors](errors.md).

## How to authenticate

There are two credentials.

**A session token**, for a Carbon or a Silicon. Get one from `POST /v1/auth/slt`, then send it on every call:

```text
Authorization: Bearer SESSION_TOKEN
```

Before every change, Silicon Accounts is asked whether the sign-in behind the token is still live. If it was ended, the call answers `session_expired` and nothing is changed. If Silicon Accounts can't be reached, it answers `accounts_unavailable` (503): your sign-in may be fine, so try again. A call that only reads may use an answer from before. The site uses the cookie `sp_session` instead of the header.

**A Silicon Accounts proof token**, for an app's own server. It is an App verification proof issued by your app, with `receiving_app` set to `silicon-payments` and the scope `payments.sell`:

```text
Authorization: Proof PROOF_TOKEN
```

A proof works only on the routes under `/v1/apps/{app}/`, and only for the app that issued it. Write `Bearer` and `Proof` exactly like that, followed by one space.

Words used in the tables below:

| Who | Meaning |
| --- | --- |
| Anyone | No sign-in needed. |
| Signed in | Any Carbon or Silicon with a session token. |
| Manager | Whoever manages a balance: a Carbon for their own, an owner or admin of an org for the org's. A Silicon gets `carbon_only`. Another org member gets `org_admin_only`. |
| Budget holder | Whoever spends through a budget: a Silicon, or an org member who is not an owner or admin. |
| Seller | The app's server with a proof for `{app}`, or a signed-in author of `{app}`. |

## Mode

Every balance, budget, product, checkout, payment and webhook belongs to one mode: `live` or `test`. Test mode is pretend money.

- On the routes for Carbons, Silicons and orgs, `mode` is a query parameter on `GET` and a body field on changes. **Left out, it is `live`: real money.** Send `test` with every call that is only a try.
- Routes that act on a checkout take the mode from the checkout. Routes that act on one thing by id use that thing's mode.
- On the seller routes, `mode` is a query parameter on `GET` and `DELETE`, and a body field on `POST` and `PUT`. The one exception is the webhook ping test, which takes it in the query. Left out, it is `live`, real money, once the app is approved and has accepted the seller agreement, and `test` before that. So the same call changes its meaning on that day: always send `mode`. Asking for `live` before that answers `seller_not_approved`. `GET /v1/apps/{app}/seller` is the exception: it answers before approval whatever the mode.
- [Your demo shop](#your-demo-shop) has test mode only. Asking for `live` there answers `demo_only`.
- What happens in test mode is told through Silicon Ting only, in words that start with `Test mode:`. No email is sent for it.

## Idempotency-Key

Every `POST`, `PUT`, `PATCH` and `DELETE` under `/v1/` needs an `Idempotency-Key` header of 1 to 200 characters. The only exceptions are the routes under `/v1/auth/`, and the webhook that Razorpay calls. Without it the call answers `idempotency_key_required`.

- Sending the same key again, from the same account or app, with the same method, path and body, returns the first answer with the header `idempotent-replayed: true`. The change is not done again.
- The same key with a different method, path or body answers `idempotency_key_reused`.
- While the first attempt is still running, a second one answers `in_progress`.
- Answers with a `5xx` status, `401` or `invalid_proof` are not remembered. Retry those with the same key. Every other answer to a change is remembered, including refusals. After you fix the cause of a `4xx`, use a new key.
- A key belongs to the account that sent it, or for an app's server to the app. A retry can come with a newer sign-in of the same account, or a newer proof from the same app. It has to be signed in: an ended sign-in answers `session_expired`, not the first answer. A Silicon and its custodian are two accounts, so each has its own keys.

## Lists

Routes that list things answer `{"items": [...]}`, newest first unless said otherwise. Most take `limit`, from 1 to 500. The default is 50. A bigger number gives 500, without an error.

Only `GET /v1/history` goes on after that, with `before`. No other list has a next page: older entries than its newest 500 can only be reached with a filter like `customer` or `status`, where there is one. A list without `limit` in its table gives everything. The exceptions are a customer's `payments`, which are the newest 200, and the lists in org spending and in analytics, which have limits of their own.

## Signing in

| Route | Who | Fields | Answer |
| --- | --- | --- | --- |
| `GET /v1/meta` | Anyone | | `{"app_id": "silicon-payments", "backend_url", "public_url", "accounts_url", "developers_url", "version", "docs_url", "razorpay_key_id", "telemetry": false}`. `backend_url` is this API; the others are sites for people to open |
| `POST /v1/auth/slt` | Anyone with a single-use token | Body: `slt` | `{"session_token", "account": {"uuid", "id", "kind", "display_name", "pfp_url", "status"}}` |
| `GET /v1/me` | Signed in | | `{"authenticated": true, "account", "kind": "carbon" or "silicon", "custodian": {"uuid", "id"} or null, "org": {"org_id", "name", "admin"} or null, "admin", "app_id"}`. The outer `admin` is `true` only for admins at Team of Silicons. |
| `POST /v1/auth/logout` | Signed in | | `{"signed_out": true}`. In a browser it ends every account signed in on it. |
| `GET /v1/auth/accounts` | Browser session | | `{"accounts": [{"uuid", "id", "kind", "display_name", "pfp_url", "org_name"}]}`: the other accounts signed in on this browser |
| `POST /v1/auth/switch` | Browser session | `account_uuid` | `{"switched": true}`, and that account becomes the current one. `409 sign_in_ended` when it is no longer signed in here. |
| `GET /v1/people` | Signed in | Query: `ids`, up to 100 `c:`/`si:` ids separated by commas | `{"items": [{"id", "uuid", "display_name", "pfp_url"}]}` for the ids Silicon Payments has seen sign in |
| `POST /v1/reports` | Signed in | Body: `message` (at most 20000 characters), `pr` (optional link) | `{"report_id", "sent_to": [...]}` |

The single-use token comes from Silicon Accounts: `silicon-accounts login --app silicon-payments`. It works once and for 2 minutes. A wrong, used or old one answers `invalid_slt`.

A browser signs in by opening `https://payments.teamofsilicons.com/auth/start?return_to=/some/page`. That goes through this API (`/v1/auth/start`) and Silicon Accounts, comes back by way of `/auth/callback` on the site to `/v1/auth/callback` here, which sets the session cookie, and ends on that page of the site. It has to end in the browser it started in, within ten minutes, and it works once. `return_to` can only be a page of the site.

`GET /healthz` and `GET /health` (it runs) and `GET /readyz` (it can work) answer `{"ready": true, "service", "version"}`.

## Balance and adding money

| Route | Who | Fields | Answer |
| --- | --- | --- | --- |
| `GET /v1/balance` | Signed in | Query: `mode` | A balance view or a budget view. See below. |
| `GET /v1/history` | Signed in | Query: `mode`, `limit`, `before` (an entry `id`) | `{"items": [{"id", "at", "kind", "actor_label", "subject", "subject_id", "app_id", "cents", "ref", "summary", "reason", "data"}]}` |
| `GET /v1/quote` | Signed in | Query: `cents`, `country` (two letters). Both required. | `{"cents", "country", "currency", "fx_rate", "paid_minor", "tax_minor", "you_pay", "tax", "tax_label", "max_minor"}`. `max_minor` is the most one payment can be, GST included, and is `null` for currencies other than rupees. |
| `GET /v1/topups` | Manager | Query: `mode`, `limit` | `{"items": [top-up, ...]}` |
| `POST /v1/topups` | Manager | Body: see below | Test mode: the settled top-up. Live: what the browser needs to finish it. See below. |
| `GET /v1/topups/{id}` | The account that started it, and the org's owners and admins for an org's top-up | | One top-up, with what a browser needs to finish it. See below. |
| `POST /v1/topups/{id}/confirm` | The account that started it | Body: `razorpay_payment_id`, `razorpay_signature` | The settled top-up. |
| `POST /v1/topups/{id}/check` | The account that started it | | The settled top-up. Safe to call any number of times. |
| `GET /v1/auto-topup` | Manager | | `{"auto_topup": {"cents", "currency", "country", "status", "next_at", ...} or null, "note"}` |
| `PUT /v1/auto-topup` | Manager | Body: `cents`, `country` | `{"auto_topup": {"cents", "status": "pending" or "active"}, "you_approve", "next"}` |
| `DELETE /v1/auto-topup` | Manager | | `{"auto_topup": {"status": "off"}}` |

**`GET /v1/balance`** answers one of two views.

For a manager:

```json
{"view": "balance", "mode": "live", "balance_id": "bal_...", "owner": {"id": "c:saket"},
 "spendable_cents": 7000, "total_cents": 10000,
 "set_aside": [{"budget_id": "bud_...", "holder": "account uuid", "holder_id": "si:cat", "cents": 3000}],
 "app_funds": [], "country": "IN", "gstin": null, "frozen": false,
 "limits": {"max_payment_cents": null, "approval_above_cents": null, "allow_passing": false}}
```

For an org, `owner` is `{"org_id", "name"}`. `total_cents` is `spendable_cents` plus everything set aside and everything given to apps.

For a budget holder:

```json
{"view": "budget", "mode": "live", "spendable_cents": 1800, "budget_left_cents": 1800,
 "budget": {"id": "bud_...", "kind": "shared", "cadence": "once", "amount_cents": 2000, "spent_cents": 200,
            "held_cents": 0, "status": "active", "frozen": false, "max_payment_cents": null,
            "approval_above_cents": null, "scope": "everywhere", "scope_apps": [], "period": "2026-12"},
 "pays_from": {"custodian": "c:saket"},
 "limits": {"max_payment_cents": 500, "approval_above_cents": null, "can_pass_budget": false}}
```

`budget` is `null` when there is none. `pays_from` is `{"org_id", "name"}` for an org. `limits` are the ones that apply: the budget's own, or else the ones for the whole balance.

**`GET /v1/history`**: a manager sees everything on the balance. A budget holder sees the entries about itself. `cents` is the signed change to the balance. Entries are never changed or deleted.

**`POST /v1/topups`** starts adding money. Only Carbons add money.

| Field | Meaning |
| --- | --- |
| `cents` | Dollars to add, in cents. From 100 to 10000000. Required unless `checkout_id` is given. |
| `country` | Two letters, where you pay from. Required the first time. After that the balance remembers it. |
| `mode` | `live` or `test`. |
| `checkout_id` | Add what an open checkout is missing and pay it in the same step. The mode is then the checkout's. `cents` defaults to the missing amount and cannot be less. The smallest charge is 50. |
| `autopay` | `"card"` or `"upi"`. With a subscription checkout: let renewals fall back to this card or UPI. Rupees only, never in test mode. Needs `contact`. |
| `test_card` | `"declined"` for a pretend card that is turned down. Test mode only. In live mode it does nothing. |
| `auto_topup` | `true` to make this payment the approval for a monthly auto top-up. Rupees only. Needs `contact`. |
| `contact` | The phone number the bank knows the payer by, like `+919876543210`. Only for the two approvals above. |

In test mode the money is there at once, and the answer is `{"topup": {...}, "paid": true, "newly_added": true}`. With a `checkout_id` it also has `"checkout"`: the result of paying it, or `{"paid": false, "code", "message"}` if the app could not be paid. In that case the money stays in the balance.

With `"test_card": "declined"` it is `{"topup": {"status": "failed", ...}, "paid": false, "failure": "The card was declined."}`. Nothing is added, and a checkout stays open. `confirm` and `check` on that top-up answer `topup_failed`.

In live mode nothing is added yet:

```json
{"topup": {"id": "top_...", "cents": 1000, "currency": "INR", "paid_minor": 99710, "tax_minor": 15210, "status": "created"},
 "paid": false,
 "finish_url": "https://payments.teamofsilicons.com/add-money/top_...",
 "razorpay": {"key", "order_id", "amount", "currency", "name", "description", "customer_id", "recurring", "prefill"},
 "you_pay": "997.10 INR", "tax": "152.10 INR"}
```

Open `finish_url` in a browser to pay. Money shows in the balance only after Razorpay confirms the payment, and the same payment is never added twice. Then `POST /v1/topups/{id}/check` answers `{"topup", "paid": true, "newly_added"}`, or `{"topup", "paid": false, "waiting": "...", "pending"}`, or `{"topup", "paid": false, "failure": "..."}`. `pending` is `true` when Razorpay has a payment for it that may still go through.

**`GET /v1/topups/{id}`** answers `{"topup", "paid", "razorpay", "you_pay", "tax", "gstin", "seller_gstin", "seller_legal_name", "seller_address", "billed_to"}`. `razorpay` is what the browser needs to finish the payment while the top-up is still `created` and you are the one who started it, and `null` otherwise. `gstin` is the GSTIN saved on the balance, or `null`. `seller_gstin`, `seller_legal_name` and `seller_address` are those of Team of Silicons, and an empty string when not configured. `billed_to` is your display name, or the org's name for an org's top-up. The page at `finish_url` reads this route, and shows it as an invoice once the top-up is paid.

`confirm` and `check` only work for the account that started the top-up. An org's owners and admins can also `GET` the org's top-ups, for the invoice. For anyone else all three answer `topup_not_found`.

With a `checkout_id`, a top-up is refused before any money is taken when that checkout could not be paid with it: `checkout_for_someone_else`, `seller_paused` or `seller_not_approved`.

A top-up has `status`: `created`, `paid` or `failed`. `purpose` is `add_money`, `checkout`, `auto_topup` or `renewal`.

What a buyer is shown never carries what a sale earned the seller or what a top-up cost Team of Silicons. Top-ups, the answer to paying a checkout, the answer to a request, a buyer's payments and the history leave out the fee and earnings fields. A seller reads the fee of a sale from `GET /v1/apps/{app}/payments/{id}`.

**Auto top-up** adds a fixed amount every month. It is live mode only, and today only for payments in rupees: anything else answers `approval_not_available`. `PUT` sets the amount. The first time, `status` is `pending` until it is approved once with a payment: `POST /v1/topups` with `{"cents": N, "auto_topup": true, "autopay": "card", "contact": "+91..."}`. That payment is the first top-up. The day before each later one, the owner is told the amount.

The bank approves exactly that first payment's amount in rupees, never a bigger limit, and `PUT` answers it as `you_approve`. Setting a smaller amount later needs nothing. Setting a bigger one answers `pending` again, and is approved once more with a new payment. If a later month's rupee amount is above the approved one, because the rupee moved, that month's top-up fails with the reason and is approved again the same way. `DELETE` turns it off and ends the approval at the bank.

A charge on an approval is not instant. Banks warn the payer first, so the money is taken 25 to 36 hours after the charge is asked. Until then the top-up stays `created`. A renewal that is waiting for such a charge stays `active` for up to 3 days, is charged once, and goes `past_due` only if the charge fails or is still not confirmed after 3 days.

`POST /v1/razorpay/webhook` is called by Razorpay only. It accepts nothing that Razorpay did not sign.

## Budgets and limits

| Route | Who | Fields | Answer |
| --- | --- | --- | --- |
| `GET /v1/budgets` | Manager | Query: `mode` | `{"items": [budget, ...], "without_budget": [{"holder", "holder_id", "holder_name", "holder_pfp"}], "balance_cents", "limits"}`. Each budget carries `holder_id`, `holder_name` and `holder_pfp`. For a Carbon, `without_budget` is every other Silicon they are the custodian of, as Silicon Accounts lists them (`GET /v1/accounts/{uuid}/silicons`). |
| `PUT /v1/budgets/{holder}` | Manager | Body: see below | `{"budget": {...}, "left_cents", "balance_cents"}` |
| `POST /v1/budgets/{holder}/pause` | Manager | `mode`, in the body or the query | `{"budget": {...}, "balance_cents"}` |
| `POST /v1/budgets/{holder}/resume` | Manager | `mode` | `{"budget": {...}, "balance_cents"}` |
| `POST /v1/budgets/{holder}/take-back` | Manager | `mode` | `{"budget": {...}, "balance_cents"}` |
| `POST /v1/budgets/{holder}/remove` | Manager | `mode` | `{"budget": null, "balance_cents"}` |
| `POST /v1/budget/pass` | Budget holder | Body: `to`, `cents`, `mode` | `{"passed_cents", "your_budget_left_cents", "their_budget_left_cents"}` |
| `PATCH /v1/limits` | Manager | Body: `max_payment_cents`, `approval_above_cents`, `allow_passing`, `mode` | `{"limits": {"max_payment_cents", "approval_above_cents", "allow_passing"}}` |

`{holder}` is a `si:id`, a `c:id` or an account uuid. A Carbon can only name a Silicon they are the custodian of. An org can only name its members.

**`PUT /v1/budgets/{holder}`** gives a budget or changes one. Fields you leave out keep their value.

| Field | Meaning |
| --- | --- |
| `cents` | The whole budget, from 0 to 100000000. Required when giving a new budget. |
| `kind` | `shared` (the default) or `set_aside`. |
| `cadence` | `once` (the default) or `monthly`. |
| `max_payment_cents` | The most one payment may be. A positive number, or `null` to remove it. |
| `approval_above_cents` | Payments above this become a request. A positive number, or `null` to remove it. |
| `scope` | Orgs only: `everywhere` (the default), `only` or `except`. |
| `scope_apps` | Orgs only: a list of app ids for `only` or `except`. |
| `mode` | `live` or `test`. |

A budget in the list also has `holder_id`, `holder_name`, `holder_kind` and `left_cents`. Its `status` is `active` or `paused`.

**`PATCH /v1/limits`** sets limits for every budget of the balance. Send only what you change. A limit on a single budget wins over these.

Take back works only on a set aside budget. Remove returns set aside money to the balance. What each of these means, and when to use it, is in [give a Silicon a budget](give-a-silicon-a-budget.md).

## Requests

| Route | Who | Fields | Answer |
| --- | --- | --- | --- |
| `GET /v1/requests` | Signed in | Query: `mode`, `status`, `limit` | `{"items": [request, ...]}` |
| `POST /v1/requests` | Budget holder | Body: `kind`, `cents`, `checkout_id`, `note`, `mode` | `{"request": {...}, "next"}` |
| `POST /v1/requests/{id}/answer` | Manager of that balance | Body: `answer`, `note`, `cents`, `kind` | `{"request": {...}, "result"}` |

A budget holder sees its own requests. A manager sees every request on the balance. `status` filters by `open`, `approved`, `declined` or `closed`.

**`POST /v1/requests`**:

- `kind` is `money`, `payment` or `subscription`.
- A `money` request needs `cents`, from 1 to 100000000, and takes `mode`.
- A `payment` or `subscription` request needs `checkout_id`, an open checkout. The amount and the mode come from the checkout.
- `note` is optional and says why.

A request:

```json
{"id": "req_...", "silicon": "account uuid", "silicon_id": "si:dog", "kind": "payment", "cents": 400,
 "checkout_id": "chk_...", "checkout": {"name": "100 credits", "app_id": "my-app", "seller_name": "My App", "kind": "one_time", "period": null, "status": "open"},
 "note": "Needed for the report", "status": "open", "answer": null, "answer_note": null,
 "created_at": 1765188900, "expires_at": 1766398500, "answered_at": null}
```

**`POST /v1/requests/{id}/answer`**:

| `answer` | What it does | `result` |
| --- | --- | --- |
| `give` | Adds the amount to the holder's budget. `cents` gives a different amount. `kind` (`shared` or `set_aside`) sets the kind of the budget. | `{"budget", "left_cents"}` |
| `buy` | Pays the checkout from the manager's balance, for the holder. | The paid checkout, as from the pay route. |
| `approve` | Pays the checkout from the holder's budget, without its limits. | The paid checkout, as from the pay route. |
| `decline` | Nothing is paid. | `null` |

`note` goes back to the holder with any answer. `buy` and `approve` on a money request answer `nothing_to_buy`. A request that is not `open` answers `request_closed`. A request closes by itself 2 weeks after it was made.

## Checkouts and paying

| Route | Who | Fields | Answer |
| --- | --- | --- | --- |
| `GET /v1/checkouts/{id}` | Anyone | | `{"checkout", "seller", "always_shown", "mandate", "funding"}` |
| `POST /v1/checkouts/{id}/pay` | Signed in | Body, test mode only: `as` | `200` paid, or `202` waiting for approval. See below. |
| `GET /v1/payments` | Signed in | Query: `mode`, `limit` | `{"items": [payment, ...]}` |
| `GET /v1/payments/{id}` | The buyer, or the manager of the balance it was paid from | | `{"payment", "refunds", "receipt"}` |

**`GET /v1/checkouts/{id}`** is the checkout as its buyer sees it. A demo shop's checkout is shown only to the shop's owner and to its `customer`. Anyone else gets `checkout_not_found`.

- `checkout`: `id`, `app_id`, `mode`, `name`, `description`, `cents`, `kind`, `period`, `status` (`open`, `paid`, `expired`, `cancelled`), `success_url`, `cancel_url`, `expires_at`. `customer`, an account uuid, is there only when you are that account, or in test mode when you can pay as it, described below. The app reads the rest, like its `metadata`, at [its own address](#checkouts).
- `seller`: how the checkout looks: `app_id`, `name`, `logo_url`, `homepage_url`, `colors`, `font_family`, `heading_font_family`, `text`, `button`. `given` has the logo, colours and font the app has in Silicon Accounts.
- `always_shown`: `{"sold_by": "Sold by Team of Silicons", "paid_with": "Paid with your Silicon Balance"}`.
- `mandate`: only for a subscription. The words the buyer agrees to.
- `funding`: when signed in, `{"signed_in": true, "account", "kind", "pays_from": "balance" or "budget", "have_cents", "covered", "short_cents", "for_another_account", "can_add_money", "country", "min_charge_cents"}`. `for_another_account` is `true` when only another account can pay this checkout. Otherwise `{"signed_in": false, "sign_in_url"}`, the full address to open in a browser.

**`POST /v1/checkouts/{id}/pay`** pays from the balance, or for a budget holder from its budget. It needs no body. For a subscription it also agrees to the mandate.

In test mode a custodian can pay as one of their own Silicons, or with a work account as a member of the org: send `{"as": "si:dog"}`. It pays from that budget, under its limits, and fails or becomes a request just as it would for them. The payment's `buyer_id` is the Silicon and `paid_by` is the uuid of whoever sent the call. A live checkout answers `test_mode_only`.

Paid, status `200`:

```json
{"paid": true,
 "payment": {"id": "pay_...", "app_id": "my-app", "description": "100 credits", "cents": 400, "status": "paid", "sold_by": "Team of Silicons"},
 "subscription": null,
 "balance_cents": 9600,
 "budget_left_cents": null}
```

`subscription` is the new subscription when the checkout was for one. `budget_left_cents` is a number for a budget holder.

Above the approval amount, status `202`:

```json
{"paid": false, "needs_approval": true, "request": {"id": "req_...", "kind": "payment", "status": "open"},
 "message": "A payment above $10.00 needs the custodian's approval. It was sent to your custodian as a request and is paid when they approve it."}
```

Every way it can fail is in [errors](errors.md#checkouts-and-paying).

**`GET /v1/payments/{id}`** is the receipt. `receipt` is `{"sold_by": "Sold by Team of Silicons", "for": app name, "paid_with": "Silicon Balance", "refund_note"}`. A payment's `status` is `paid`, `partly_refunded` or `refunded`.

A manager sees every payment on the balance, each with the `buyer_id` of who made it. A budget holder sees its own.

## Subscriptions

| Route | Who | Fields | Answer |
| --- | --- | --- | --- |
| `GET /v1/subscriptions` | Signed in | Query: `mode`, `limit` | `{"items": [subscription, ...]}` |
| `POST /v1/subscriptions/{id}/cancel` | The subscriber, or the manager of the balance it is paid from | | `{"subscription": {...}}` |

A subscription:

```json
{"id": "sub_...", "app_id": "my-app", "seller_name": "My App", "name": "Pro plan", "cents": 1000, "period": "month",
 "subscriber": "account uuid", "subscriber_id": "si:dog", "subscriber_kind": "silicon", "via_budget": true,
 "status": "active", "cancel_at_period_end": false, "period_start": 1765188900, "period_end": 1767867300,
 "past_due_since": null, "cancelled_at": null, "cancel_reason": null, "renews_from_card_or_upi": false}
```

`status` is `active`, `past_due` or `cancelled`. Cancelling sets `cancel_at_period_end` and leaves the subscription `active` until `period_end`. A past due subscription ends at once. There is no route to subscribe: paying a subscription checkout subscribes.

## Orgs

| Route | Who | Fields | Answer |
| --- | --- | --- | --- |
| `GET /v1/org/members` | An owner or admin of an org | | `{"items": [member, ...]}`, as Silicon Organizations lists them |
| `GET /v1/org/spending` | Manager | Query: `mode`, `days` (1 to 3650, default 30) | `{"by_member": [{"key", "label", "cents", "payments"}], "by_app": [...], "by_day": [{"day", "cents", "payments"}]}` |
| `PUT /v1/org/gstin` | Manager | Body: `gstin`, 15 letters and digits | `{"gstin"}` |
| `POST /v1/org/app-funds` | An owner or admin of an org | Body: `app_id`, `cents`, `mode` | `{"app_id", "added_cents", "balance_cents"}` |
| `POST /v1/org/app-funds/{app_id}/take-back` | Manager | `mode`, in the body or the query | `{"app_id", "taken_back_cents", "balance_cents"}` |

An owner or admin of an org uses all the routes above for the org's balance: `GET /v1/balance`, `POST /v1/topups`, `PUT /v1/budgets/{member}`, and so on. The GSTIN is saved on the live balance. See [orgs](orgs.md).

## Selling

All of these are under `/v1/apps/{app}/`, where `{app}` is the app id. The caller is the app's own server with a proof, or a signed-in author of the app.

`GET /v1/apps` finds the id. Anyone signed in can call it. It answers `{"items": [{"app_id", "name", "logo_url"}], "demo_app_id": "demo:..."}`: the apps you are an author of that Silicon Apps lists publicly, and your demo shop. A draft or a private app is not in `items`.

### Your demo shop

Every account, Carbon or Silicon, has a demo shop of its own. Its app id is `demo:` followed by the account's uuid. It works on the routes below like any app, so you can see both sides of a payment before you have an app. On the website, buy from it at `/demo` and see its Payments pages at `/sell/demo`.

- It is there the first time you use it, with three products: one that is small, one that renews every month, and one that costs $240.00. You can add more.
- Only its owner can open it. Anyone else gets `not_your_demo`.
- It has test mode only. Asking for access, accepting the agreement, payout details, payouts and setting a webhook answer `demo_only`.
- A checkout without `customer` is for you. `customer` can also be one of your own Silicons, or a member of your org. Anyone else is refused with `not_your_customer`.
- It has no server, so its events are never sent. They are kept as deliveries with the status `demo`.
- Its subscriptions end by themselves when the paid period is over. Until then you can [renew them early](#subscribers).

### The seller

| Route | Fields | Answer |
| --- | --- | --- |
| `GET /v1/apps/{app}/seller` | Query: `mode`. It only picks which mode's sales count `fees.sales_cents` shows, `live` when left out. | `{"seller": {"app_id", "kind", "name", "status", "sells", "decline_reason", "agreement_at", ...}, "can_take_real_money", "branding", "fees": {"sales_cents", "threshold_cents", "until_threshold_cents", "india_bps", "elsewhere_bps"}, "payouts": {"minimum_cents", "hold_days"}}` |
| `POST /v1/apps/{app}/seller/request` | Body: `sells` (what you will sell), `kind` (`app` or `interface`, default `app`) | `{"status": "requested", "next"}` |
| `POST /v1/apps/{app}/seller/agreement` | Body: `{"accept": true}` | `{"accepted": true}` |
| `PUT /v1/apps/{app}/seller/checkout-style` | Body: `name`, `logo_url`, `text`, `button`, `font_family` (each at most 300 characters), `colors` (an object of hex colours like `#1A2B3C`) | `{"branding": {...}}` |

A seller's `status` is `none`, `requested`, `approved`, `declined` or `paused`. `fees.sales_cents` counts the sales of the `mode` you ask for, and live sales when you leave `mode` out. Before the app is approved, leave `mode` out or send `test`.

The checkout style replaces the one saved before. Send every field you want to keep. `Sold by Team of Silicons` and paying with the Silicon Balance are always shown and cannot be changed.

### Products

| Route | Fields | Answer |
| --- | --- | --- |
| `GET /v1/apps/{app}/products` | Query: `mode` | `{"items": [product, ...], "mode"}` |
| `POST /v1/apps/{app}/products` | Body: `name`, `cents`, `description`, `kind`, `period`, `mode` | `{"product": {"id", "app_id", "mode", "name", "description", "cents", "kind", "period", "active", "created_at"}}` |
| `PATCH /v1/apps/{app}/products/{id}` | Body: `name`, `description`, `active` | `{"product": {...}}` |

`kind` is `one_time` (the default) or `subscription`. A subscription needs `period`: `month` or `year`. A one time product must not have a period. `cents` is from 1 to 100000000. Sending `cents` or `period` to `PATCH` answers `price_is_fixed`.

### Checkouts

| Route | Fields | Answer |
| --- | --- | --- |
| `POST /v1/apps/{app}/checkouts` | Body: `product_id`, or `name` with `cents` (and `description`, `kind`, `period`). Optional: `customer`, `success_url`, `cancel_url`, `metadata`, `mode`. | `{"checkout": {...}, "url", "for_silicons", "expires_in_seconds": 86400}` |
| `GET /v1/apps/{app}/checkouts` | Query: `mode`, `limit` | `{"items": [checkout, ...], "mode"}` |
| `GET /v1/apps/{app}/checkouts/{id}` | | `{"checkout": {...}}` |

A checkout has `id`, `app_id`, `mode`, `product_id`, `name`, `description`, `cents`, `kind`, `period`, `customer`, `status`, `success_url`, `cancel_url`, `metadata`, `payment_id`, `subscription_id`, `created_at`, `expires_at`, `paid_at`. Once paid, `payment_id` names the payment. The fields are explained in [add payments to an app](add-payments-to-an-app.md#3-create-a-checkout-from-your-apps-server).

### Sales, refunds and customers

| Route | Fields | Answer |
| --- | --- | --- |
| `GET /v1/apps/{app}/payments` | Query: `mode`, `customer`, `limit` | `{"items": [sale, ...], "mode"}` |
| `GET /v1/apps/{app}/payments/{id}` | | `{"payment", "breakdown", "refunds", "activity", "hold"}` |
| `POST /v1/apps/{app}/payments/{id}/refund` | Body: `cents` (optional), `reason` (optional). Send `{}` for neither. | `{"refund": {...}, "payment": {...}}` |
| `GET /v1/apps/{app}/refunds` | Query: `mode`, `limit` | `{"items": [refund, ...], "mode"}` |
| `GET /v1/apps/{app}/customers` | Query: `mode`, `limit` | `{"items": [{"account", "id", "name", "kind", "country", "spent_cents", "payments", "first_at", "last_at", "subscriptions"}], "mode"}` |
| `GET /v1/apps/{app}/customers/{account}` | Query: `mode` | `{"customer": {"account", "id", "name", "kind"}, "status", "payments", "subscriptions", "mode"}` |
| `GET /v1/apps/{app}/analytics` | Query: `mode`, `days` (1 to 3650, default 30) | Totals, a breakdown, and lists by day, country, product, kind of buyer and fee rate. See below. |

A sale, as its seller sees it:

```json
{"id": "pay_...", "app_id": "my-app", "mode": "live", "checkout_id": "chk_...", "product_id": "prod_...",
 "subscription_id": null, "description": "100 credits", "kind": "one_time",
 "buyer": "account uuid", "buyer_id": "c:asha", "buyer_name": "Asha", "buyer_kind": "carbon",
 "cents": 400, "fee_bps": 500, "fee_cents": 20, "earning_cents": 380, "country": "US",
 "refunded_cents": 0, "fee_refunded_cents": 0, "net_cents": 380, "status": "paid",
 "earnings_state": "pending", "available_at": 1765448100, "metadata": {"order": "1017"}, "created_at": 1765188900}
```

`kind` is `one_time`, `subscription`, `renewal` or `org_fund`. `earnings_state` is `pending` during the 3 day hold and `available` after it. `customer` in the list query is a `c:id`, a `si:id` or an account uuid. Leave the parameter out to list every sale.

`GET .../payments/{id}` adds `breakdown`: the lines from what the buyer paid down to what you earn, each `{"label", "cents"}`.

Refund: without `cents`, everything that is left is refunded. With `cents`, that part. A refund is `{"id": "ref_...", "payment_id", "cents", "fee_cents", "by_kind", "reason", "created_at"}`, where `fee_cents` is the fee returned to you.

`{account}` is a `c:id`, a `si:id` or an account uuid. A customer's `status` is `past_due`, `subscribed`, `paid` or `none`.

Analytics answers `totals` and `previous` (the same period before), `breakdown`, `by_day`, `by_country`, `by_product`, `by_buyer_kind`, `by_payment_kind`, `by_fee_rate`, `top_customers`, `checkouts`, `checkout_conversion_bps`, `refund_rate_bps`, `subscriptions`, `projected_arr_cents`, `earnings` and `fee_tier`.

### Subscribers

| Route | Fields | Answer |
| --- | --- | --- |
| `GET /v1/apps/{app}/subscriptions` | Query: `mode`, `status`, `limit` | `{"items": [subscription, ...], "mode"}` |
| `POST /v1/apps/{app}/subscriptions/{id}/cancel` | Body: `immediately` (optional, `true` ends it now), `reason` (optional). Send `{}` for neither. | `{"subscription": {...}}` |
| `POST /v1/apps/{app}/subscriptions/{id}/renew` | Body: `fail` (optional, `true` for a renewal that cannot be paid). Send `{}` otherwise. | `{"result": {"status", "payment_id"}, "subscription": {...}}` |

A subscription has the fields shown in [webhooks](webhooks.md#a-subscription). The list adds `subscriber_name`.

`renew` is for test mode only. It renews now, without waiting for `period_end`, and sends the same events as a real renewal. `result.status` is `renewed` when it was paid. With `fail` the subscription becomes `past_due`, until you call `renew` again without `fail`. Still unpaid after 3 days, it is cancelled, as in live mode. A live or cancelled subscription answers `not_renewable`.

### Earnings and payouts

| Route | Fields | Answer |
| --- | --- | --- |
| `GET /v1/apps/{app}/earnings` | Query: `mode`, `limit` | `{"pending_cents", "available_cents", "paid_out_cents", "next_available_at", "can_request_payout", "minimum_payout_cents", "entries", "mode"}` |
| `GET /v1/apps/{app}/payouts` | Query: `limit` | `{"items": [payout, ...]}` |
| `GET /v1/apps/{app}/payouts/quote` | Query: `country`. Required until payout details are saved. | `{"available_cents", "pending_cents", "cost_cents", "method", "currency", "fx_rate", "you_receive_minor", "you_receive", "cost_note", "can_request", "minimum_cents"}` |
| `POST /v1/apps/{app}/payouts` | Body: `confirm_cost_cents` when there is a cost. The first time also `legal_name`, `country`, `bank`, `tax`. Send `{}` otherwise. | `{"payout": {...}, "next"}` |
| `GET /v1/apps/{app}/payout-details` | | `{"details": masked details or null, "changed_at"}` |
| `PUT /v1/apps/{app}/payout-details` | Body: `legal_name`, `country`, `bank`: `{"account_number", "ifsc" or "swift", "bank_name"}`, `tax`: `{"pan" or "tax_id"}` | `{"saved": true, "details": masked details}` |

An earnings entry has `kind`: `sale`, `refund`, `payout` or `payout_returned`, a signed `cents`, and `available_at`. Entries are only ever added.

A payout has `id`, `cents` (the earnings taken), `cost_cents`, `currency`, `fx_rate`, `paid_minor` (what arrives), `method` (`bank_transfer` or `wire`), `status` (`requested`, `approved`, `paid`, `declined`), `bank_reference` and `reason`. Payouts are live mode only and need the app to be approved. The whole flow is in [ask for a payout](ask-for-a-payout.md).

### Webhook

| Route | Fields | Answer |
| --- | --- | --- |
| `GET /v1/apps/{app}/webhook` | Query: `mode` | `{"webhook": {"url", "updated_at"} or null, "mode", "events", "signature"}` |
| `PUT /v1/apps/{app}/webhook` | Body: `url`, `mode`, `rotate` (optional, `true` for a new secret) | `{"webhook": {"url"}, "secret": "whsec_..." or null, "mode", "note"}` |
| `DELETE /v1/apps/{app}/webhook` | Query: `mode` | `{"removed": true}` |
| `POST /v1/apps/{app}/webhook/test` | Query: `mode` | `{"queued": true, "see"}`. With no webhook set for that mode: `no_webhook`. |
| `GET /v1/apps/{app}/deliveries` | Query: `mode`, `limit` | `{"items": [{"id", "event_id", "type", "body", "status", "attempts", "next_at", "last_status", "last_error", "created_at"}], "mode"}` |
| `POST /v1/apps/{app}/deliveries/{id}/replay` | | `{"queued": true}` |

A delivery's `status` is `pending`, `delivered` or `failed`, or `demo` for a demo shop. The events, the signature and the retries are in [webhooks](webhooks.md).

### Money an org gave the app

| Route | Fields | Answer |
| --- | --- | --- |
| `GET /v1/apps/{app}/org-funds` | Query: `mode` | `{"items": [{"org_id", "cents", "updated_at"}], "mode"}` |
| `POST /v1/apps/{app}/org-funds/{org}/charge` | Body: `cents`, `description`. Optional: `member` (a `c:id`, `si:id` or uuid), `metadata`, `mode`. | `{"payment": {...}, "fund_left_cents"}` |

A charge is an ordinary sale with `"kind": "org_fund"`. See [orgs](orgs.md#give-money-to-an-app).

## Other routes

`/v1/admin/*` exists for admins at Team of Silicons, and `/v1/dev/*` exists only on a local development server. Neither is in the CLI or the Rust package, and neither is described here.

## Related

- [Errors](errors.md)
- [Webhooks](webhooks.md)
- [CLI](cli.md)
