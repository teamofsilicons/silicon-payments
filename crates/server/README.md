# Payments server

Last updated: 2026-12-29

## What this is

The backend of Silicon Payments: one Rust program, `payments-api`, with the API, the ledger and the timed jobs. The website's pages, the `silicon-payments` command, other apps' backends and Razorpay call it. It has no pages. All money and all data go through here.

## How it works

A request goes through `src/main.rs`, which holds the settings, the routes and three steps that run around every route:

1. `auth::cross_origin` lets the pages of the site, and no other address, read the answers with the sign-in cookie (CORS). It leaves out what no page calls, like Razorpay's webhook.
2. `auth::protect` refuses a browser change that does not come from the site's own address, and adds the security headers.
3. `idempotent` makes changes safe to repeat. Every change under `/v1/` needs an `Idempotency-Key` header. It first checks who is calling, and hands that account on to the route, so Silicon Accounts is asked once. The first answer is saved in `operations` for that account or app, and the same key from the same one gets the same answer again, also after signing in again. Someone it doesn't recognise is refused, and gets no saved answer. Sign-in, the local test routes and Razorpay's webhook are left out.

Then one of four files answers:

| File | Addresses | Who calls it |
|---|---|---|
| `src/auth.rs` | `/v1/auth/*`, `/v1/me` | Sign-in, for everybody |
| `src/api.rs` | `/v1/balance`, `history`, `quote`, `topups`, `auto-topup`, `budgets`, `limits`, `requests`, `checkouts`, `payments`, `subscriptions`, `org/*`, `people`, `reports`, `razorpay/webhook` | Carbons, Silicons and orgs; Razorpay |
| `src/seller.rs` | `/v1/apps`, `/v1/apps/{app}/*`: products, checkouts, customers, refunds, earnings, payouts, webhook, analytics, org funds | An app's backend, or one of its authors |
| `src/admin.rs` | `/v1/admin/*` | Admins at Team of Silicons |

`payments-api migrate` brings the database up to date and ends. `payments-api serve` is the server; it never changes the tables. `/healthz` says that the program runs and asks nobody. `/readyz` says that it can work: its database answers and is up to date, and it is not stopping. `/v1/meta` says which version and addresses this server has. Every endpoint is described in [docs/api.md](../../docs/api.md); there is no OpenAPI file.

- **Money** moves only in `src/ledger.rs`. Each function runs in one database transaction, locks the balance first, and writes the history in the same transaction. `src/money.rs` has the rules that need no database: fees, currencies, smallest amounts and periods.
- **Razorpay** (`src/razorpay.rs`) only brings money in and sends refunds back. A top-up counts once Razorpay confirms it, and one payment is never added twice.
- **Who is calling:** a person or a Silicon sends a session token, in a cookie or a header. The server asks Silicon Accounts at that moment whether the sign-in is live, so an ended sign-in cannot spend. The account's profile and org are read on every request. An app's backend sends an app proof from Silicon Accounts instead.
- **Signing in with a browser:** `start` keeps a row in `oauth_flows` for ten minutes and gives the browser a secret of its own in a cookie. The row has only the secret's checksum, and the secret is never in an address. `callback` needs it, makes the session, and sets its cookie once. Asked again, by a reload or a browser that asks twice, it only opens the page. A browser can have three sign-ins open, one per tab.
- **Only reading:** a GET made with `read` instead of `get` in the list of routes may use an answer from before. `TokenChecker` (in `silicon-accounts-client`) asks once per token, and each copy keeps one connection open on which Silicon Accounts says when a sign-in ends. While that is down, an answer counts for 3 minutes at most. Use `read` only for a route that changes nothing. Some reads bring a change along, like filling a monthly budget: that code calls `auth::before_changing` first, and the request starts again with a live check.
- **Timed jobs** (`src/worker.rs`) run inside the same program every 30 seconds: renewals and their reminders, monthly budgets, auto top-ups, webhooks to sellers, notifications, and once a day a check that our records match Razorpay's.
- **Notifications** (`src/notify.rs`) are written to `outbox` in the same transaction as the change. The jobs then send them through Silicon Ting, and by email when Postmark is set.

## Run and test it

The local stack is in the [main README](../../README.md#run-it-locally). In short: `python3 scripts/dev.py accounts`, `cargo build`, `python3 scripts/dev.py api`. The server is then at http://localhost:8860.

```sh
cargo test -p silicon-payments-server   # money rules, signatures, sign-in helpers; needs no database
# Signing in with a browser, on two copies. Each test makes its own database there, so use a Postgres you throw away.
PAYMENTS_TEST_DATABASE_URL=postgres://postgres@127.0.0.1:5432/postgres cargo test -p silicon-payments-server -- --ignored
python3 scripts/acceptance.py           # every rule, against the local stack and Razorpay's test mode
```

## Settings and addresses

All are environment variables, read when the server starts. `src/endpoints.rs` has every address and its default; the rest are read in `main()` in `src/main.rs`.

| Setting | What it does |
|---|---|
| `PAYMENTS_ENCRYPTION_KEY` | 32 bytes in base64. Seals saved sign-ins, saved answers and payout details. Required. |
| `PAYMENTS_APP_SECRET` | This app's secret at Silicon Accounts. Required. |
| `PAYMENTS_DATABASE_URL` | The database. Required. |
| `PAYMENTS_BIND` | Where to listen, `0.0.0.0:8080` by default |
| `PAYMENTS_DB_CONNECTIONS` | Most database connections of one copy, 5 by default and 2 at least. Whoever waits 5 seconds for a free one gets `busy`. |
| `PAYMENTS_TIMER` | `on` by default. With `off` the server does nothing by itself: no renewal, no charge, no webhook, no notification. For a practice copy of real data ([deploy/pods](../../deploy/pods/README.md)). |
| `PAYMENTS_DRAIN_SECONDS` | How long a copy that is stopping still takes requests, 5 by default. Meanwhile `/readyz` says 503. |
| `SILICON_PAYMENTS_BACKEND_URL` | This server's own address |
| `SILICON_PAYMENTS_URL` | The site's address. Only its pages may read answers with the sign-in cookie, browser changes are accepted only from it, and sign-in returns to it. It has to be under the same domain as this server, or browsers don't send the cookie. |
| `SILICON_ACCOUNTS_BACKEND_URL` | Silicon Accounts. The server asks it where people sign in. |
| `SILICON_ORGANIZATIONS_BACKEND_URL`, `SILICON_APPS_BACKEND_URL`, `SILICON_TING_BACKEND_URL` | The other Silicon services. With another Accounts than ours they are off until you name them. |
| `SILICON_DEVELOPERS_URL` | Where app authors manage their apps, as a link |
| `RAZORPAY_KEY_ID`, `RAZORPAY_KEY_SECRET`, `RAZORPAY_WEBHOOK_SECRET` | Razorpay |
| `PAYMENTS_RAZORPAY_URL`, `PAYMENTS_FX_URL`, `PAYMENTS_POSTMARK_URL` | Razorpay's API, the exchange rates and Postmark. Changed only by tests. |
| `PAYMENTS_ENVIRONMENT` | `production`, `staging` or `development`; `production` when it is not set. `production` refuses to start without `https` addresses, `PAYMENTS_DELIVERY=live`, live Razorpay keys, the webhook secret, and Razorpay's and Postmark's own addresses. The other two refuse a live key. The `/v1/dev/*` routes exist only in `development`. |
| `PAYMENTS_DELIVERY` | `live` by default. `local` only writes notifications down and sends none |
| `PAYMENTS_ADMINS` | Account uuids of admins, with commas between them |
| `PAYMENTS_POSTMARK_TOKEN` | Email. Without it only Silicon Ting is used, and emails wait in `outbox`. |
| `PAYMENTS_GSTIN`, `PAYMENTS_LEGAL_NAME`, `PAYMENTS_ADDRESS` | Printed on invoices |
| `PAYMENTS_LOG` | How much is logged, `info` by default. One JSON object per line. |

## Where data is kept

In Postgres. The tables are in [`migrations/`](../../migrations), which `payments-api migrate` applies. Run it before a new version starts: `/readyz` says 503 `database_not_migrated` until then. The version before must keep working on the changed tables, so a change only adds. The history is only ever added to.

## Things that surprise people

- Several copies run side by side ([deploy/pods/README.md](../../deploy/pods/README.md)). Nothing is kept in memory that another copy would need, no transaction is open while another service is asked, and work on a timer claims its rows first (`src/worker.rs`, `src/pod.rs`).
- Amounts are whole cents of dollars. Test mode is pretend money in the same tables, with `mode` = `test`, and never mixes with real money.
- A Silicon has no balance of its own. It spends from its custodian's balance, through a budget.
- An older server has to work on a database that a newer one has changed, because a release that fails goes back by itself ([deploy/README.md](../../deploy/README.md)). So a migration only does what the version before can live with.
- If a caller hangs up halfway, the change still finishes. Repeat the call with the same `Idempotency-Key` to get its answer.
