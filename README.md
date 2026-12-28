# Silicon Payments

Last updated: 2026-12-26

How money works in the Silicon ecosystem: one Silicon Balance per Carbon and per org, budgets for Silicons, checkouts for apps, and the seller and admin pages around them. What it must do is in [understanding/UNDERSTANDING.md](understanding/UNDERSTANDING.md); how to use it is in [docs/](docs/README.md).

## What is where

| Path | What |
|---|---|
| [`crates/server`](crates/server/README.md) | The API, the ledger, Razorpay, webhooks, the daily jobs. No pages. |
| [`crates/client`](crates/client/README.md) | The Rust package apps use. |
| [`crates/cli`](crates/cli/README.md) | The `silicon-payments` command. Bundles `docs/`. |
| [`web`](web/README.md) | The site: balance, budgets, requests, checkout, seller Payments pages, the demo shop, admin, docs. `web/server` is its own small server code, the only thing pages talk to. |
| [`docs`](docs/README.md) | Guides and reference, shown at `/docs` and by `silicon-payments docs`. |
| `scripts` | The local stack and the tests that drive it. |
| `deploy` | How it runs at https://payments.teamofsilicons.com, with real money: [deploy/README.md](deploy/README.md). |

Each main folder has its own README about how its code works. When you change code in a folder, update its README and its Last updated date.

## Run it locally

Needs Rust, pnpm, Python 3, Postgres 16 (`PG_BIN`), and a checkout of Silicon Accounts next to this folder (`SILICON_ACCOUNTS_DIR`).

```sh
cp .env.example .env                 # put the Razorpay test keys in it
python3 scripts/dev.py accounts      # own Postgres + a local Silicon Accounts with mocks
cargo build
python3 scripts/dev.py api           # the server, http://localhost:8860
(cd web && pnpm install && pnpm dev) # the site, http://localhost:8861; leave it running
python3 scripts/demo.py              # 45 days of pretend business to look at
python3 scripts/demo.py session owner   # a session token; set it as the sp_session cookie
```

`python3 scripts/dev.py reset` empties the database. The admin of the local stack is `c:tosadmin`.

## Test it

GitHub can test this repo with [test.yml](.github/workflows/test.yml): the Rust tests and clippy, the server on an empty Postgres, the website build, and that the Python scripts compile. For now it is started by hand (Actions, Test, Run workflow), and it has not completed a full run yet. The Python scripts below need Razorpay's test keys or a local Silicon Accounts, so they are run by hand on your own machine.

```sh
cargo test                           # money maths, fees, signatures, the CLI tree
python3 scripts/acceptance.py        # every rule in UNDERSTANDING.md, against Razorpay test mode; wants an empty database
python3 scripts/cli_check.py         # the real CLI binary against the local stack
python3 scripts/numbers.py           # what each kind of payment costs and keeps, as a table; wants an empty database
python3 scripts/refund_cost.py       # what a full refund takes out of the Razorpay balance, in rupees
```

One Razorpay call has not succeeded on this account yet (see Not done here). To run the server's side of it anyway:

```sh
python3 scripts/razorpay_standin.py &      # passes everything to Razorpay except payments/create/recurring
PAYMENTS_RAZORPAY_URL=http://127.0.0.1:8864/v1 python3 scripts/dev.py api
PAYMENTS_RAZORPAY_URL=http://127.0.0.1:8864/v1 python3 scripts/acceptance.py mandates
```

Start the stand-in and run the checks with `STANDIN_WAIT=1` to test the live timing instead: the charge is accepted but the money comes later, so the server has to wait, charge once, and renew when it lands.

The acceptance run pays real Razorpay test orders, so it needs the test keys and a network, and Razorpay sometimes rate-limits it.

## Not done here

- The Payments tab on developers.teamofsilicons.com is written but not live: it belongs to the developer site, not this repo, and as of 2026-12-26 it is not committed there (`developer/components/developer/tabs/payments.tsx` in a local Silicon Accounts checkout; production sets nothing, a local stack sets `NEXT_PUBLIC_SILICON_PAYMENTS_URL`) is a link to `/sell/{app}` here, not the pages themselves: this service accepts only its own sessions. A signed-out visit to that address signs in through Silicon Accounts and lands on the page. The tab shows for whoever can open the app's Accounts settings; an author who only publishes does not see it there.
- Charging an approved card or UPI again (auto top-up, renewals when the balance is short) has not succeeded against Razorpay yet. Razorpay enabled the call on 2026-12-09 (support ticket #22291637), so `POST payments/create/recurring` is no longer "URL not found", but its test mode does not behave as its own docs say (`docs/payments/recurring-payments/cards/test-cards`, `.../upi/test-mode`: a repeat charge finishes in about 5 minutes with no bank notice). On this account: the docs' Visa `4100 2800 0000 1007` and RuPay `6527 6589 0000 1005` are refused at approval as "not eligible for recurring payments", in Razorpay's own checkout too; the Mastercard `5305 6200 0006 0000` is approved (token `status: failed`, `recurring_details.status: confirmed`) and every charge on it answers "Payment failed" (`input_validation_failed`), whether the approval came from the scripts or from the real checkout; UPI Autopay charges answer `SERVER_ERROR`. `GET /v1/accounts/me/features` with the test key lists `charge_at_will` but not `recurring_card_mandate` or `caw_upi`, which is probably why. So the two checks were skipped until 2026-12-25; everything around the call is tested against Razorpay, and the call's success and its day-later timing with `scripts/razorpay_standin.py` (see Test it). In live mode the wait cannot be skipped for Indian cards and UPI: Razorpay takes the money 36 hours (cards) or 25 hours (UPI) after the bank's notice, and refuses a notice with an earlier time. Other developers report the same in late 2026 and none shows a repeat charge finishing in test mode: github.com/karthikraoofficial/agentpay-guard/pull/327 (same "URL not found" until Charge at Will replaced Subscriptions, then the debit 36 hours after the notice answered HTTP 500 six times), github.com/razorpay/razorpay-node/issues/498, github.com/harisshakeel/Jarso/pull/56. Not known: what Razorpay charges for recurring payments. Follow-up ticket #22310696 (2026-12-09), which asked Razorpay to fix this, was closed around 2026-12-16 and moved to #22411052; no answer seen yet. On 2026-12-25 the call behaved differently: Razorpay accepts the charge, the payment stays `created` for some minutes and then fails with `token_not_eligible` ("Token is not confirmed for recurring payments"), and the features list now has `caw_upi`. The acceptance script had already ended those approvals by then, which could be the reason, so a repeat charge on an approval that is left alone is still to be tried. The script now checks the waiting when it meets it, instead of skipping the two checks. Since 2026-12-10 Razorpay's list of a customer's tokens also comes back empty in test mode, so the scripts look an approval up by its id.
- In live mode a bank takes a charge on an approval 25 to 36 hours after it is asked (Razorpay's recurring docs; test mode is instant). The server waits up to 3 days and charges once per renewal. This timing is tested only with the stand-in's `STANDIN_WAIT=1`, never against a live bank. The same docs say a UPI Autopay charge created on the last day of the approval's cycle fails; whether a monthly approval's cycle is the calendar month or starts on the approval day is not checked.
- An approval is for the exact rupee amount of its first payment (the bank shows that, never a 15,000 limit). The price is fixed in dollars, so when the rupee weakens a later month's amount is above the approval: that auto top-up fails and is approved again, and a renewal with an empty balance goes past due. Not decided: charge the approved rupees and add slightly fewer dollars instead.
- Live-mode prices are not charged here (no live payment had been made as of 2026-12-25). Razorpay's public price list matches what test mode charged. The live account also has Razorpay's new-merchant offer (seen in its dashboard on 2026-12-08: 76 days left, Rs 5,00,000 of transaction value): no platform fee on domestic payments until either runs out; GST on the fee, prepaid, corporate, Amex and Diners cards, EMI and all international cards are outside it.
- The invoice does not say which kind of GST was charged (IGST, or CGST + SGST) for a buyer without a GSTIN, because the buyer's state is not asked for.
