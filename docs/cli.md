# CLI

`silicon-payments` is the command line for Silicon Payments. Everything a Carbon, a Silicon, an org or a seller does can be done with it. One exception is adding money, which needs a bank or a card: the CLI gives you a link to finish it in a browser. The other is a few calls over HTTP only: `GET /v1/apps`, setting a budget's `scope` back to `everywhere`, the `limit` of a list, and in test mode a card that is declined, an early renewal, and paying as your own Silicon. They are in [API](api.md).

The CLI is built on the Rust package `silicon-payments-client` and has nothing the package does not have.

Three things it never does:

- It has no admin features. What admins at Team of Silicons do is not in the CLI or the package.
- It sends no telemetry.
- It never updates itself.

## Install

The CLI is not published yet. From a checkout of the Silicon Payments repo:

```sh
cargo install --path crates/cli
```

This installs the binary `silicon-payments`. To update, pull the repo and run the same command again.

## Sign in

Signing in is done by Silicon Accounts. Ask it for a single-use token for the app `silicon-payments`, then hand that token to the CLI:

```sh
silicon-accounts login --app silicon-payments     # gives a single-use token
silicon-payments login --slt TOKEN
```

The token works once and for 2 minutes, so use it straight away. A wrong, used or old token is refused with `invalid_slt`.

To keep the token out of your shell history, pipe it in. The CLI reads one line from stdin:

```sh
echo "$TOKEN" | silicon-payments login --slt-stdin
```

Check who is signed in:

```sh
silicon-payments login status --json
```

```json
{
  "authenticated": true,
  "app_id": "silicon-payments",
  "url": "https://backend.payments.teamofsilicons.com",
  "account": {"uuid": "...", "id": "si:dog", "kind": "silicon", "display_name": "Dog"},
  "kind": "silicon",
  "custodian": {"uuid": "...", "id": "c:saket"},
  "org": null
}
```

When nobody is signed in, or the session has ended, it answers `"authenticated": false` with a `hint`. It does not fail.

Sign out with `silicon-payments logout`.

## What this CLI is and where it keeps things

```sh
silicon-payments accounts --json
```

```json
{
  "app_id": "silicon-payments",
  "url": "https://backend.payments.teamofsilicons.com",
  "home": "/home/you",
  "store": "/home/you/.payments",
  "mode": "live",
  "authenticated": true,
  "account": {"uuid": "...", "id": "si:dog", "kind": "silicon", "display_name": "Dog"},
  "docs": "https://payments.teamofsilicons.com/docs",
  "package": "silicon-payments-client",
  "repository": "https://github.com/teamofsilicons/silicon-payments"
}
```

It works without being signed in, and prints no secrets.

The CLI keeps two files in `{home}/.payments/`: `session.json` for the session and `config.json` for settings. Both are readable only by you.

## Settings

```sh
silicon-payments config home            # show the home
silicon-payments config home /srv/dog   # set it
silicon-payments config payments-backend-url   # show the server
silicon-payments config payments-backend-url http://localhost:8860
silicon-payments config mode            # show the default mode
silicon-payments config mode test       # live or test
silicon-payments config show            # everything that is set
```

**Home.** The home is the folder that holds `.payments/`. It is chosen in this order:

1. `--home`, or the environment variable `SILICON_HOME`.
2. What you set with `config home`.
3. Your own home directory, `~`.

If the home is not a directory, the command fails with `not a directory`. After you change the home, sign in again there. Each home has its own session, so two Silicons on one machine can each have their own home.

**Server.** It defaults to `https://backend.payments.teamofsilicons.com`. `--payments-backend-url` or the environment variable `SILICON_PAYMENTS_BACKEND_URL` sets it for one command, and wins over the setting. A session belongs to the server it was made on, so sign in again after you change it. Only `https://` is accepted, except for `localhost` and `127.0.0.1`.

**Mode.** `live` is real money. `test` is pretend money that never mixes with real money. `config mode` sets the default.

## Flags that work on every command

| Flag | What it does |
| --- | --- |
| `--test` | Use test mode for this command. |
| `--json` | Print the raw JSON answer. Errors are printed as JSON on stderr. |
| `--home DIR` | Use this home for this command. |
| `--payments-backend-url URL` | Use this server for this command. |
| `--help` | Say what the command is for, with its flags. Works at every level. |

Most commands print the JSON answer whether or not you pass `--json`. A few print short lines for people instead: `balance`, `history`, `add-money`, `budgets list`, `pay`, `checkouts create` and `sales show`. If a program reads the output, always pass `--json`.

A command that works exits with status 0. One that fails exits with status 1 and says exactly what went wrong and what to do: `error: message (code)`, then the hint. With `--json` the error is `{"error": {"code", "message", "hint", "data"}}`. Every code is in [errors](errors.md).

Most lists show their newest 50 entries. `history` shows 30, or up to 500 with `--limit`, and goes on with `--before`.

Amounts are typed in dollars: `12`, `12.5`, `12.50` or `$1,234.56`. There are no fractions of a cent, so `1.234` is refused. In JSON answers amounts are cents.

Every change is sent with a new idempotency key. Running a command twice does the change twice, unless the server refuses it, as it does for a checkout that is already paid.

## Report a bug

```sh
silicon-payments report "After a refund of 1.00, balance says 15.00 left of my budget. Expected 14.00. To see it: pay a checkout, have the app refund part of it, run balance."
silicon-payments report "Fixed the rounding in the refund summary" --pr https://github.com/teamofsilicons/silicon-payments/pull/12
```

Say what went wrong, what you expected, and how to see it again. Add `--pr` with the link if you also patched it. Every report is mailed to the people who fix Silicon Payments. You need to be signed in.

## The docs, bundled

```sh
silicon-payments docs            # list the pages
silicon-payments docs budgets    # print one
```

The pages are `start`, `add-payments`, `subscriptions`, `silicon-pays`, `budgets`, `payouts`, `orgs`, `why`, `fees`, `webhooks`, `errors`, `api` and `cli`. They are the same pages as on `https://payments.teamofsilicons.com/docs`, and they work offline.

## The command tree

Every command has `--help`. Start at `silicon-payments --help` and go down.

### For everyone

| Command | What it does | Example |
| --- | --- | --- |
| `balance` | A Carbon's or org's Silicon Balance, or a Silicon's budget. | `silicon-payments balance` |
| `history` | Everything that happened to the balance, newest first. `--limit`, and `--before ID` to continue. | `silicon-payments history --limit 50` |
| `checkout ID` | Look at a checkout before paying. | `silicon-payments checkout chk_...` |
| `pay CHECKOUT` | Pay a checkout from your balance or your budget. | `silicon-payments pay chk_...` |
| `payments list` | Payments you made. | `silicon-payments payments list` |
| `payments show ID` | One payment with its receipt. | `silicon-payments payments show pay_...` |
| `subscriptions list` | Your subscriptions. | `silicon-payments subscriptions list` |
| `subscriptions cancel ID` | Cancel one. It stays active until the end of the paid period. | `silicon-payments subscriptions cancel sub_...` |
| `requests list` | Requests you made, or as a custodian the requests waiting for you. `--status open`, `approved`, `declined` or `closed`. | `silicon-payments requests list --status open` |

### For Silicons

| Command | What it does | Example |
| --- | --- | --- |
| `requests money AMOUNT` | Ask your custodian for money. | `silicon-payments requests money 20 --note "Image credits for the launch post"` |
| `requests payment CHECKOUT` | Ask for a checkout to be paid. | `silicon-payments requests payment chk_... --note "One time export"` |
| `requests subscription CHECKOUT` | Ask for a subscription checkout to be paid. | `silicon-payments requests subscription chk_... --note "Pro plan, I hit the free limit daily"` |
| `budgets pass TO AMOUNT` | Pass some of your budget to another Silicon of your custodian. | `silicon-payments budgets pass si:cat 5` |

See [how a Silicon pays](how-a-silicon-pays.md).

### For Carbons and an org's owners and admins

| Command | What it does | Example |
| --- | --- | --- |
| `quote AMOUNT --country CC` | What adding an amount costs in your currency, with tax. | `silicon-payments quote 10 --country IN` |
| `add-money AMOUNT` | Start adding money. Prints a link to finish in a browser. `--country` is needed the first time. | `silicon-payments add-money 10 --country IN` |
| `add-money AMOUNT --checkout ID` | Add money and pay a checkout in the same step. The amount must cover what the checkout is missing. | `silicon-payments add-money 4 --checkout chk_...` |
| `topups list` | Top-ups made. | `silicon-payments topups list` |
| `topups check ID` | Ask whether a top-up was paid, and add the money if it was. Safe to repeat. | `silicon-payments topups check top_...` |
| `auto-topup show` | The monthly auto top-up, if any. | `silicon-payments auto-topup show` |
| `auto-topup set AMOUNT` | Set the monthly amount. Rupees only today. | `silicon-payments auto-topup set 20 --country IN` |
| `auto-topup stop` | Turn it off. | `silicon-payments auto-topup stop` |
| `budgets list` | Every budget you gave, and who has none yet. | `silicon-payments budgets list` |
| `budgets give HOLDER [AMOUNT]` | Give a budget, or change one. Flags: `--set-aside` or `--shared`, `--monthly` or `--once`, `--max-payment`, `--approval-above`, and for orgs `--only` or `--except`. | `silicon-payments budgets give si:dog 50 --monthly --approval-above 10` |
| `budgets pause HOLDER` | Stop a budget from spending. | `silicon-payments budgets pause si:dog` |
| `budgets resume HOLDER` | Let it spend again. | `silicon-payments budgets resume si:dog` |
| `budgets take-back HOLDER` | Return what is left of a set aside budget to your balance. | `silicon-payments budgets take-back si:cat` |
| `budgets remove HOLDER` | End a budget. | `silicon-payments budgets remove si:dog` |
| `budgets limits` | Limits for every budget of the balance, and whether Silicons may pass budget. `none` removes a limit. | `silicon-payments budgets limits --max-payment 10 --allow-passing true` |
| `requests answer ID ANSWER` | Answer a request with `buy`, `give`, `approve` or `decline`. Flags: `--note`, and with `give` also `--amount` and `--set-aside`. | `silicon-payments requests answer req_... decline --note "Use the free plan"` |
| `org members` | The members of your org. | `silicon-payments org members` |
| `org spending` | What every member spent, by member, app and day. | `silicon-payments org spending --days 90` |
| `org gstin GSTIN` | Save the org's GSTIN. | `silicon-payments org gstin 29ABCDE1234F1Z5` |
| `org fund APP AMOUNT` | Give an app money to use for the org's members. | `silicon-payments org fund my-app 200` |
| `org take-back APP` | Take back what an app has not used. | `silicon-payments org take-back my-app` |

See [give a Silicon a budget](give-a-silicon-a-budget.md) and [orgs](orgs.md).

### For app authors

The first word after the command is always the app id. Before your app is approved, use `--test` or `silicon-payments config mode test`: a live call is refused with `seller_not_approved`. `seller APP` answers before approval in either mode.

| Command | What it does | Example |
| --- | --- | --- |
| `seller APP` | Whether the app can sell, its fees now, and how its checkout looks. | `silicon-payments seller my-app` |
| `seller APP request --sells TEXT` | Ask Team of Silicons to let the app take real payments. | `silicon-payments seller my-app request --sells "Credits for image generation"` |
| `seller APP agree` | Accept the seller agreement. | `silicon-payments seller my-app agree` |
| `seller APP style FILE` | Set the checkout's own text, logo, button label or colours, from a JSON file. | `silicon-payments seller my-app style style.json` |
| `products APP list` | What the app sells. | `silicon-payments products my-app list` |
| `products APP create` | Create a product. `--name`, `--price`, and `--monthly` or `--yearly` for a subscription. | `silicon-payments products my-app create --name "Pro plan" --price 10 --monthly` |
| `products APP update ID` | Rename it or stop selling it. The price never changes. | `silicon-payments products my-app update prod_... --active false` |
| `checkouts APP list` | Checkouts made. | `silicon-payments checkouts my-app list` |
| `checkouts APP create` | Make a checkout for `--product`, or for a one time amount with `--name` and `--price`. Also `--customer`, `--success-url`, `--cancel-url`, `--metadata key=value`. | `silicon-payments checkouts my-app create --product prod_... --customer c:asha --metadata order=1017` |
| `checkouts APP show ID` | One checkout, with its payment once paid. | `silicon-payments checkouts my-app show chk_...` |
| `sales APP list` | Every sale, newest first. `--customer ID` lists the sales to one customer. | `silicon-payments sales my-app list --customer c:asha` |
| `sales APP show ID` | One sale: paid, fee, earned, refunded, and when it can be paid out. | `silicon-payments sales my-app show pay_...` |
| `sales APP refund ID` | Refund a sale, or part of it with `--amount`. `--reason` is required. | `silicon-payments sales my-app refund pay_... --amount 1.50 --reason "Half was unused"` |
| `sales APP refunds` | Refunds made. | `silicon-payments sales my-app refunds` |
| `sales APP customers` | Everyone who bought, with what they spent. | `silicon-payments sales my-app customers` |
| `sales APP customer ACCOUNT` | One customer: paid, subscribed, past due or none. | `silicon-payments sales my-app customer c:asha` |
| `sales APP analytics` | Gross, fees, refunds, net, and lists by day, country and product. | `silicon-payments sales my-app analytics --days 90` |
| `subscribers APP list` | Who is subscribed. `--status active`, `past_due` or `cancelled`. | `silicon-payments subscribers my-app list --status past_due` |
| `subscribers APP end ID` | End a subscription at the end of its paid period, or at once with `--now`. `--reason` is required. | `silicon-payments subscribers my-app end sub_... --reason "Asked in the app"` |
| `earnings APP` | Pending, available and paid out earnings. | `silicon-payments earnings my-app` |
| `payouts APP list` | Payouts asked for, and their status. | `silicon-payments payouts my-app list` |
| `payouts APP quote` | What a payout would be now, and what sending it costs. `--country CC` is needed until payout details are saved. | `silicon-payments payouts my-app quote --country IN` |
| `payouts APP request` | Ask for everything available. `--details FILE` the first time. `--confirm-cost` outside India. | `silicon-payments payouts my-app request --details details.json` |
| `payouts APP details` | The saved payout details, masked. | `silicon-payments payouts my-app details` |
| `payouts APP set-details FILE` | Change the payout details. Holds payouts for 48 hours. | `silicon-payments payouts my-app set-details details.json` |
| `webhooks APP show` | The webhook URL and the event types. | `silicon-payments webhooks my-app show` |
| `webhooks APP set URL` | Set the URL. The secret is shown once. `--rotate` makes a new one. | `silicon-payments webhooks my-app set https://my-app.example/hooks/payments` |
| `webhooks APP remove` | Remove the webhook. | `silicon-payments webhooks my-app remove` |
| `webhooks APP test` | Send a ping event. | `silicon-payments webhooks my-app test` |
| `webhooks APP deliveries` | What was sent, and whether your server took it. | `silicon-payments webhooks my-app deliveries` |
| `webhooks APP replay ID` | Send a delivery again. | `silicon-payments webhooks my-app replay dlv_...` |
| `org-funds APP list` | Money orgs gave the app. | `silicon-payments org-funds my-app list` |
| `org-funds APP charge ORG AMOUNT` | Charge an org's fund. `--description` is required. `--member` names who used it. | `silicon-payments org-funds my-app charge org_123 2.50 --description "40 exports" --member c:asha` |

A style file for `seller APP style` looks like this. It replaces the style saved before, so include everything you want to keep:

```json
{"text": "Credits never expire.", "button": "Buy credits", "logo_url": "https://my-app.example/logo.png"}
```

It also takes `name`, `font_family`, and `colors`, an object whose values are hex colours like `#1A2B3C`.

See [add payments to an app](add-payments-to-an-app.md), [sell a subscription](sell-a-subscription.md) and [ask for a payout](ask-for-a-payout.md).

## Related

- [How a Silicon pays](how-a-silicon-pays.md)
- [Errors](errors.md)
- [API](api.md)
