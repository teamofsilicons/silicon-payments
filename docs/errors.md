# Errors

Every error from Silicon Payments says exactly what went wrong and why, and usually what to do about it.

## The shape of an error

An error is an HTTP status of 400 or above, with this JSON body:

```json
{
  "error": {
    "code": "not_enough_balance",
    "message": "The Silicon Balance has $3.00 and this costs $4.00. Nothing was charged.",
    "hint": "Pay the missing amount at the checkout, or add money on the Silicon Payments site.",
    "data": {"have_cents": 300, "need_cents": 400, "short_cents": 100}
  }
}
```

- `code` is stable and made for programs. Decide from this.
- `message` says what happened and why. It is made for reading. Do not match on its wording, because it can change.
- `hint` says what to do. It is not always there.
- `data` carries numbers and ids that go with the error. It is not always there.

In the Rust package an error is `silicon_payments_client::Error` with the fields `status`, `code`, `message`, `hint` and `data`. The CLI prints `error: message (code)` and the hint, and exits with status 1. With `--json` it prints the JSON above on stderr.

How to read the status:

| Status | Meaning | Retry? |
| --- | --- | --- |
| `400`, `422` | The request itself is wrong. | No. Fix the request. |
| `401` | Not signed in, or the sign-in ended. | Sign in again, then retry with the same idempotency key. |
| `402` | There is not enough money where it was needed. | Only after money or budget was added, with a new idempotency key. |
| `403` | You are not allowed, or something is paused or frozen. | Not until whoever decided it changes it. |
| `404` | It does not exist, or it is not yours. | No. |
| `409`, `410` | It is not in a state where this can be done. | Not as it is. Read the code. |
| `500`, `502`, `503` | Something could not be reached or saved. Nothing was changed. | Yes, with the same idempotency key. |

Things that are not yours answer `404`, the same as things that do not exist. So guessing ids reveals nothing about what exists.

A request whose body is not JSON, or that lacks `Content-Type: application/json`, is refused before it reaches Silicon Payments' own checks. That answer is plain text and does not have the shape above.

## Every request

| Code | Status | When it happens | What to do |
| --- | --- | --- | --- |
| `invalid_input` | 422 | A field is missing or has a value that is not accepted. The message names the field. | Fix that field. |
| `idempotency_key_required` | 400 | A change was sent without an `Idempotency-Key` header. | Send any unique value of 1 to 200 characters. |
| `idempotency_key_reused` | 422 | The key was already used for a different change. | Use a new key for a new change. |
| `in_progress` | 409 | The first attempt with this key is still running. | Retry in a moment with the same key. If it stays, the server was stopped in the middle and never repeats it: look whether the change was made before you send it with a new key. |
| `not_found` | 404 | There is no such API endpoint. | Check the path against [API](api.md). |
| `invalid_origin` | 403 | A browser sent a change from another site. | Call the API from your server, not from a page on another origin. |
| `origin_required` | 403 | A change came with the browser session cookie but no `Origin` and no `Authorization` header. | Send `Authorization: Bearer ...`. |
| `sealed_with_another_key` | 500 | The server was started with another encryption key than the one this was saved with. Nothing was changed. | Only whoever runs the server can put this right. |
| `internal_error` | 500 | The request could not be completed. | Retry. If it stays, report it: `silicon-payments report`. |
| `database_error` | 500 | The change could not be saved. Nothing was charged. | Retry with the same key. |
| `busy` | 503 | Too much was asked for at once. | Retry in a moment with the same key. |
| `database_unavailable` | 503 | Only from `/readyz`: the database is not ready. | Wait. |
| `database_not_migrated` | 503 | Only from `/readyz`: the tables are older than the server. | Run `payments-api migrate`. |
| `stopping` | 503 | Only from `/readyz`: this copy of the server is stopping. Another one answers. | Nothing. |
| `service_unavailable` | 503 | A connected service could not be reached. | Retry. |
| `accounts_unavailable` | 503 | Silicon Accounts could not be reached, so nothing was changed. | Retry in a moment with the same key. |
| `organizations_unavailable` | 503 | Silicon Organizations could not be reached, so nothing was changed. | Retry in a moment with the same key. |

## Signing in

| Code | Status | When it happens | What to do |
| --- | --- | --- | --- |
| `sign_in_required` | 401 | There is no session token, or it is not a known session. | Sign in: `silicon-payments login --slt TOKEN`. In a browser open `https://payments.teamofsilicons.com/auth/start`. |
| `session_expired` | 401 | The session was signed out, or Silicon Accounts ended the sign-in. Nothing was changed. | Sign in again. |
| `invalid_slt` | 401 | The single-use token is not for Silicon Payments, was already used, or is older than 2 minutes. | Get a new one with `silicon-accounts login --app silicon-payments` and use it straight away. |
| `account_not_found` | 404 | A `c:id`, `si:id` or uuid you named does not exist or was deleted. | Check the id. |
| `carbon_only` | 403 | A Silicon tried something only a Carbon does: adding money, managing a balance, giving budgets. | A Silicon asks instead: `silicon-payments requests money AMOUNT`. |
| `org_admin_only` | 403 | A member of an org tried to manage its balance. Only owners and admins do. | Ask an owner or admin of the org. |
| `no_custodian` | 403 | A Silicon with no custodian tried to use a balance. | A Carbon must accept being its custodian in Silicon Accounts first. |
| `invalid_state` | 400 | Browser sign-in: this browser did not start this sign-in, or started it just before an update. | Start sign-in again. |
| `expired_state` | 400 | Browser sign-in took longer than 10 minutes. | Start sign-in again. |
| `sign_in_cancelled` | 400 | Browser sign-in was cancelled at Silicon Accounts. | Start sign-in again. |
| `sign_in_ended` | 409 | In a browser you switched to another account whose sign-in has ended. | Sign in to it again with Add Another Account. |

## Adding money

| Code | Status | When it happens | What to do |
| --- | --- | --- | --- |
| `balance_frozen` | 403 | Team of Silicons froze this balance. No money can be added and nothing can be paid from it. | Write to Team of Silicons to find out why. |
| `checkout_not_found` | 404 | The checkout named in the top-up does not exist. | Check the id. |
| `checkout_not_open` | 409 | The checkout named in the top-up is already paid or no longer open. Nothing was charged. | Nothing, or ask the app for a new checkout. |
| `approval_not_available` | 422 | Auto top-up, or renewals from a card or UPI, were asked for a payment that is not in rupees, or in test mode. | Keep money in the balance instead. Renewals are always paid from the balance first. |
| `over_bank_limit` | 422 | An auto top-up would charge more than 15,000 rupees. Indian bank rules need each such charge approved every time. | Choose a smaller monthly amount. |
| `over_payment_limit` | 422 | One payment in rupees would be more than Razorpay takes at once, GST included. The message has the limit. | Add the money in smaller parts. |
| `topup_not_found` | 404 | The top-up does not exist, or you did not start it. | Check the id. |
| `topup_failed` | 409 | A test top-up whose pretend card was declined was confirmed or checked. Nothing was added. | Start a new top-up. |
| `topup_not_started` | 409 | The top-up was never sent to Razorpay. | Start a new top-up. |
| `invalid_signature` | 400 | A payment confirmation was not signed by Razorpay, so no money was added. | Do not build confirmations yourself. Check the top-up: `silicon-payments topups check top_...`. |
| `payment_not_confirmed` | 409 | Razorpay has not confirmed this payment for this top-up, so no money was added. `data` has Razorpay's status. | Finish the payment, then check the top-up again. |
| `rate_unavailable` | 503 | Today's exchange rate for the currency could not be fetched, and none is known from before. | Retry in a moment. |
| `gateway_not_configured` | 503 | This server has no Razorpay keys, so real money cannot be added on it. | On a development server use test mode. |
| `gateway_refused` | 502 | Razorpay refused a request. The message carries what Razorpay said, and `data` its code. | Read the reason. Most are about the payment method. Try again or use another method. |

## Budgets and limits

| Code | Status | When it happens | What to do |
| --- | --- | --- | --- |
| `not_your_silicon` | 403 | You tried to give a budget to an account that is not a Silicon you are the custodian of. | Balance cannot be sent to another Carbon or to someone else's Silicon. |
| `not_a_member` | 403 | An org tried to give a budget to an account that is not one of its members. | Add them in Silicon Organizations first. |
| `no_budget` | 404 | Pause, resume, take back or remove was asked for a budget that does not exist. | Give a budget first: `silicon-payments budgets give`. |
| `not_set_aside` | 409 | Take back was asked for a shared budget. Its money never left the balance. | Lower or remove the budget instead. |
| `not_enough_balance` | 402 | Setting money aside needs that much in the balance. `data.short_cents` says what is missing. | Add money first, or give a shared budget, which is only a limit. |
| `not_a_budget_holder` | 409 | An account that spends its balance directly tried to pass budget or make a request. | Requests and passing are for Silicons and members with a budget. |
| `passing_not_allowed` | 403 | A Silicon tried to pass budget, and its custodian has not turned passing on. | The custodian runs `silicon-payments budgets limits --allow-passing true`. |
| `not_same_custodian` | 403 | Budget was passed to an account that is not another Silicon of the same custodian. | Pass only to a Silicon of your own custodian. |
| `no_budget` | 402 | A Silicon with no budget tried to pass budget. | Ask for a budget first. |
| `budget_paused` | 403 | A Silicon tried to pass budget while its budget is paused or frozen. | Wait until it is resumed. |
| `not_enough_budget` | 402 | A Silicon tried to pass more than it has left. | Pass a smaller amount. |

## Requests

| Code | Status | When it happens | What to do |
| --- | --- | --- | --- |
| `checkout_not_found` | 404 | The checkout in a request does not exist or is no longer open. | Ask the app for a new checkout. |
| `not_a_budget_holder` | 409 | A Carbon who spends their balance directly tried to make a request. | You do not need to ask. Pay directly. |
| `request_not_found` | 404 | The request does not exist, or is not on a balance you manage. | Check the id: `silicon-payments requests list`. |
| `request_closed` | 409 | The request was already approved, declined or closed. | Nothing. The Silicon can ask again. |
| `nothing_to_buy` | 409 | `buy` or `approve` was given to a request for money. | Answer with `give` or `decline`. |

Answering with `buy` or `approve` pays a checkout, so it can also fail with any error from the next table. The request then stays open.

## Checkouts and paying

| Code | Status | When it happens | What to do |
| --- | --- | --- | --- |
| `checkout_not_found` | 404 | There is no checkout with that id, or it is from another account's demo shop. | Ask the app for a new checkout. For a demo, sign in to the account that made it. |
| `checkout_already_paid` | 409 | The checkout is already paid. Nothing was charged again. `data.payment_id` is the payment. | Nothing. |
| `checkout_expired` | 410 | The checkout is past its `expires_at`, or no longer open. Nothing was charged. | Ask the app for a new checkout. |
| `checkout_for_someone_else` | 403 | The app opened the checkout for a different account. Nothing was charged. | Ask the app for a checkout for your own account. |
| `test_mode_only` | 403 | `as` was sent with a checkout that is not in test mode. | With real money a Silicon pays by itself: `silicon-payments pay CHECKOUT`. |
| `not_your_silicon` | 403 | `as` names an account that is not a Silicon you are the custodian of. | Name one of your own Silicons. |
| `seller_paused` | 403 | Team of Silicons paused the app. It cannot take payments right now. | Try later, or tell the app. |
| `seller_not_approved` | 403 | A live payment for an app that is not approved to take real money. | The app can use test mode until it is approved. |
| `balance_frozen` | 403 | Team of Silicons froze the balance this would be paid from. | The balance's owner writes to Team of Silicons. |
| `no_budget` | 402 | The Silicon or member has no budget, so it cannot spend. | Ask: `silicon-payments requests money AMOUNT --note "why"`. |
| `budget_frozen` | 403 | Team of Silicons froze this budget. | Tell your custodian. |
| `budget_paused` | 403 | The custodian paused this budget. | The custodian resumes it: `silicon-payments budgets resume HOLDER`. |
| `app_not_allowed` | 403 | The org chose where this budget can be spent, and this app is not included. | Ask the org's owners or admins to change the budget's scope. |
| `over_limit` | 403 | The price is above the most this budget may spend in one payment. `data.limit_cents` is the limit. | Ask the custodian to buy it: `silicon-payments requests payment CHECKOUT`. Or the custodian raises the limit. |
| `not_enough_budget` | 402 | What is left of the budget is less than the price. `data` has `have_cents`, `need_cents`, `short_cents`. | Ask for money, or ask the custodian to buy it. |
| `not_enough_balance` | 402 | The balance is less than the price. For a Silicon with a shared budget: the budget covers it but the custodian's balance does not. | A Carbon pays the missing amount at the checkout or adds money. A Silicon tells its custodian to add money. |
| `payment_not_found` | 404 | The payment does not exist, or is not yours. | Check the id: `silicon-payments payments list`. |

A payment above the budget's approval amount is not an error. The pay call answers `202` with `{"paid": false, "needs_approval": true, "request": {...}}`, and the payment waits for the custodian. See [how a Silicon pays](how-a-silicon-pays.md#when-a-payment-needs-approval).

## Subscriptions

| Code | Status | When it happens | What to do |
| --- | --- | --- | --- |
| `subscription_not_found` | 404 | The subscription does not exist, is not yours, or is not this app's. | Check the id: `silicon-payments subscriptions list`. |

A renewal that cannot be paid is not returned as an error to anyone, because nobody called. The subscription becomes `past_due`, and the people concerned are told the reason in words. The reason is the message of one of the paying errors above.

## Orgs

| Code | Status | When it happens | What to do |
| --- | --- | --- | --- |
| `org_admin_only` | 403 | A member who is not an owner or admin asked for the org's members or tried to manage its balance. | Ask an owner or admin. |
| `org_only` | 409 | A Carbon who is not acting for an org tried to give money to a specific app. | This is for orgs. Sign in with your work account. |
| `not_enough_balance` | 402 | The org's balance is less than the amount to give to an app. | Add money, or give less. |
| `not_enough_app_fund` | 402 | An app charged more than the org has given it. Nothing was charged. `data.short_cents` says what is missing. | The app asks the org to give it more. |

## Selling

| Code | Status | When it happens | What to do |
| --- | --- | --- | --- |
| `invalid_proof` | 403 | The `Authorization: Proof ...` value is not a valid app proof for Silicon Payments. | Issue an App verification proof with `receiving_app` `silicon-payments` and the scope `payments.sell`. Proofs expire, so issue a new one. |
| `wrong_app` | 403 | The proof is from one app and the path names another. | Use the app id of the app that issued the proof. |
| `not_an_author` | 403 | The signed-in account is not an author of the app. | Authors are managed in Silicon Apps. An app's own server can call with a proof instead. |
| `not_your_demo` | 403 | The app id is another account's demo shop. | Use your own. The hint names it, and so does `GET /v1/apps`. |
| `not_your_customer` | 403 | A demo shop's checkout named a `customer` who is not you, one of your Silicons or a member of your org. | Leave `customer` out to buy it yourself. |
| `demo_only` | 403 | A demo shop was asked for something only a real app has: live mode, access, the agreement, payout details, a payout or a webhook URL. | Use `mode=test`, or do it for a real app. |
| `app_not_found` | 404 | The app id is not an app or interface known to Silicon Accounts. | Check the app id. |
| `seller_not_approved` | 403 | `mode` is `live`, and the app is not approved or has not accepted the seller agreement. The message says which. | Ask for access and accept the agreement, or use `mode=test` meanwhile. |
| `seller_paused` | 403 | Team of Silicons paused the app, so it cannot open new live checkouts. | Write to Team of Silicons to find out why. |
| `already_decided` | 409 | Access was asked for an app that is already approved or paused. | Nothing. |
| `product_not_found` | 404 | The product does not exist for this app in this mode. | Products belong to one mode. Create it in the mode you are using. |
| `product_inactive` | 409 | A checkout was asked for a product that is no longer sold. | Use an active product. |
| `price_is_fixed` | 409 | An update tried to change a product's price or period. | Create a new product, and stop selling the old one with `{"active": false}`. |
| `checkout_not_found` | 404 | The checkout does not exist for this app. | Check the id. |
| `payment_not_found` | 404 | The payment does not exist for this app. | Check the id. |
| `nothing_to_refund` | 404 | The payment is already refunded in full. | Nothing. |
| `refund_too_large` | 409 | The refund is more than what is left of the payment. `data.refundable_cents` is the most that can be refunded. | Refund that much or less. |
| `subscription_not_found` | 404 | The subscription does not exist for this app. | Check the id. |
| `not_renewable` | 409 | An early renewal was asked for a subscription that is live or already cancelled. | Nothing. A live subscription renews by itself on its day. |
| `delivery_not_found` | 404 | The webhook delivery does not exist for this app. | Check the id: `silicon-payments webhooks APP deliveries`. |
| `no_webhook` | 409 | A ping test was asked for, and no webhook is set for that mode. | Set one first: `silicon-payments webhooks APP set URL`. |
| `payout_details_needed` | 422 | A payout was asked for and no payout details are saved. | Send `legal_name`, `country`, `bank` and `tax` with the request. |
| `payouts_frozen` | 403 | Team of Silicons froze payouts for this seller. | Write to Team of Silicons to find out why. |
| `payouts_held` | 409 | The bank details changed less than 48 hours ago. `data.held_until` says when the hold ends. | Wait until then. |
| `payout_details_changed` | 409 | The country of the bank account was changed while this payout was asked for. | Look at the details and ask again, with a new key. |
| `below_minimum` | 409 | Available earnings are under $50.00. `data` has `available_cents` and `pending_cents`. | Wait for the hold to pass, or for more sales. |
| `confirm_cost` | 409 | Sending the payout costs money and the cost was not confirmed. `data` is the quote. | Send `confirm_cost_cents` with the cost from the quote. |

## From the Rust package and the CLI

These never come from the server. The package and the CLI make them when a call could not be made, or its answer could not be read. Their `status` is 0, except for `unexpected_response`.

| Code | When it happens | What to do |
| --- | --- | --- |
| `unreachable` | The server could not be reached, or did not answer in time. | Check the URL and your connection, then retry. With the same idempotency key a retry never repeats a change. |
| `invalid_url` | The server URL is not `https://`. Plain `http` is only accepted for `localhost` and `127.0.0.1`. | Fix the URL: `silicon-payments config payments-backend-url`. |
| `unexpected_response` | The server answered with an error status and no error body. The `status` is the one it sent. | Check that the URL points at Silicon Payments. |
| `sign_in_required` | The CLI has no session for this server in this home. | `silicon-payments login --slt TOKEN`. |
| `slt_required` | `login` was run with neither `--slt` nor `--slt-stdin`, or with both. | Give exactly one. |
| `invalid_amount` | An amount is not dollars, like `12` or `12.50`. | There are no fractions of a cent. Write at most two decimals. |
| `invalid_mode` | `config mode` got something other than `live` or `test`. | Use `live` or `test`. |
| `not_a_directory` | The home is not a directory. | Give a folder that exists. |
| `no_home` | No home directory could be found. | Set `SILICON_HOME` or pass `--home`. |
| `store_unwritable` | The session or config file could not be written. | Check the folder's permissions, or choose another home. |
| `file_unreadable`, `invalid_json` | A JSON file given to a command could not be read, or is not JSON. | Fix the file. |
| `stdin_unreadable` | `--slt-stdin` could not read the token. | Pipe the token in. |
| `no_such_page` | `silicon-payments docs` was asked for a page that does not exist. | Run `silicon-payments docs` for the list. |

## Only for Team of Silicons

The admin routes have a few codes of their own. You will not meet them through the CLI or the package: `admin_only` (403), `seller_not_found` (404), `balance_not_found` (404), `budget_not_found` (404), `payout_not_found` (404), `wrong_status` (409), `nothing_to_send_back` (409), `refund_unclear` (409: Razorpay stopped answering, so look at the payment there before trying again), `refund_incomplete` (409: one part was sent back and a later one was not; `sent` and `not_sent_cents` say which, and the rest is a new change with a new key) and `refund_not_returned` (409: Razorpay sent nothing, and this part could not be returned to the balance either, so it has to be done by hand).

Five more codes are used inside the server when it charges a card or UPI approval on its own, for a renewal or an auto top-up. They are never returned by a route. Their message becomes the reason a subscription went past due or an auto top-up failed: `over_approval`, `needs_bank_approval`, `charge_not_confirmed` (Razorpay did not confirm the charge within 3 days), `charge_failed` and `already_charged` (a renewal is charged once, and the balance was still short).

## Related

- [How a Silicon pays](how-a-silicon-pays.md) for what to do when a payment fails
- [API](api.md)
- [CLI](cli.md)
