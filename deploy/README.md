# Deployment

Last updated: 2026-12-29

Silicon Payments runs at https://payments.teamofsilicons.com since 2026-12-10, and **takes real money with live Razorpay keys since 2026-12-25**. The site is on Vercel; the API is on its own host at https://backend.payments.teamofsilicons.com, laid out the way Silicon Contacts is (`../silicon-contacts/deploy`). Each serves only its own: the API has no pages, and the site has no API. The CLI, other apps and the site's pages all call backend.payments.teamofsilicons.com, and the sign-in cookie belongs to that name. The site is only files. Its two addresses for signing in, `/auth/start` and `/auth/callback`, are redirects to the API (`web/vercel.json`), so the return address at Silicon Accounts stays on payments.teamofsilicons.com. `SILICON_PAYMENTS_BACKEND_URL` is read when the site is built; nothing is set for our own.

This repo is public. Words in capitals, like `SERVER_ID`, stand for real values that are kept in the team's private notes. Never write them here.

| What | Where |
|---|---|
| AWS | profile `silicon-deployment`, region `us-east-2`, stack `silicon-payments-production` (`deploy/stack.json`), termination protection on |
| Host | `SERVER_ID`, `t4g.small`, Amazon Linux 2023; administration through SSM only |
| Address | `SERVER_ADDRESS`, the instance's own public address, **not an Elastic IP**: the account's limit of 10 in us-east-2 was reached then. It changes if the instance is stopped and started (a reboot keeps it). There is room now (5 of 10 used on 2026-12-26): update the stack with `ElasticIp=true`, and change the DNS record right after |
| Site | Vercel project `silicon-payments-web` (linked in `web/.vercel`), domain `payments.teamofsilicons.com` |
| DNS | Namecheap (`deploy/dns.py`): A `payments` to Vercel's `76.76.21.21`, A `backend.payments` to the host |
| Secrets | Secrets Manager `silicon-payments/production/runtime`: app secret, database URL, encryption key, Razorpay keys and webhook secret, GSTIN, legal name and address |
| Bucket | `BUCKET`: `releases/`, and hourly database dumps under `backups/`, kept 30 days and then up to 30 more as deleted versions |
| On the host | `/opt/payments/current` (release), `/etc/payments/api.env` (root only), Postgres on loopback, Caddy for HTTPS, services `payments-api`, `payments-caddy`, `payments-backup.timer` |
| Sign-in | app `silicon-payments` in Silicon Apps, private and unpublished, author `AUTHOR_ID`; return address `https://payments.teamofsilicons.com/auth/callback` |
| Admin | `ADMIN_ID`, by account uuid (`PAYMENTS_ADMINS` in `/etc/payments/api.env`) |
| Names and photos | Since 2026-12-11 Silicon Accounts production lists `silicon-payments` beside `silicon-contacts` in `ACCOUNTS_PROFILE_DIRECTORY_APP_IDS` (its runtime secret `silicon-accounts/production/runtime` and `/etc/accounts/api.env` on the Accounts host `ACCOUNTS_SERVER_ID`, then `systemctl restart accounts-api`). Without it an account lookup returns no name or photo, and Accounts refuses the list of a Carbon's Silicons (`GET /v1/accounts/{uuid}/silicons`, in Accounts since release `accounts-app-silicons`), so Budgets offers only the Silicons that signed in here |

## Release

The site, from `web/`: `vercel build --prod --yes && vercel deploy --prebuilt --prod --yes`. It needs no API release unless the API changed too. Once, for the release in which pages call the API directly (written 2026-12-29): release the API and then the site, right after each other. The new API ends every sign-in, also those of the command line and of Silicons (`migrations/0007_end_old_sign_ins.sql`), and until the new site is there nobody can sign in with a browser. The new site needs the new API: with an older one no page works. To see it first, run `vercel --yes` without `--prod`, but sign-in works only on payments.teamofsilicons.com. If `vercel build` stops with "Cannot find native binding", its install step removed the bundler's part for this Mac: run `pnpm install --frozen-lockfile --force`, set `installCommand` in `vercel.json` to `true` for that one build, and put it back.

The API:

```sh
cargo zigbuild --release --target aarch64-unknown-linux-gnu.2.34 -p silicon-payments-server --bin payments-api
python3 deploy/package.py ../silicon-accounts/.dev/production/caddy_2.11.7_linux_arm64.tar.gz   # Caddy's own release file
aws s3 cp artifacts/production/REVISION.tar.gz s3://BUCKET/releases/ --profile silicon-deployment --region us-east-2
```

Then, through SSM on the host: download the archive, check its SHA-256, extract `install.py` from it and run it as root with `--archive --sha256 --revision --secret silicon-payments/production/runtime --bucket BUCKET --environment production --admins UUID`, with the uuid from `PAYMENTS_ADMINS`. Never `staging`: that is for test keys. The installer backs up the database first and stops the services if the new release does not come up. A release is named by the hash of its contents, not by a git commit.

The host keeps 6 hours of dumps; the bucket keeps 30 days, then up to 30 more as deleted versions.

For a bad release, fix it and release again. A server does not start on a database a newer one has changed, and the first release with the addresses in `crates/server/src/endpoints.rs` changes it (migrations 5 to 8) and has its own settings. To put back the release before it: stop `payments-api`, run `DELETE FROM _sqlx_migrations WHERE version IN (5,6,7,8)` in the `payments` database, copy `/etc/payments/api.env.previous` over `/etc/payments/api.env`, point `/opt/payments/current` at the release named in `/opt/payments/previous-release`, and start `payments-api`. The extra columns and table do no harm, and installing the newer release again works; it ends every sign-in once more. A site and an API from different sides of 2026-12-29 don't work together, so put both back, the site with `vercel rollback` from `web/`.

## Going live with real money

Switched on 2026-12-25 with `deploy/switch.sh` (kept as a record: don't run it again), release `5b3cc5b2719ddda79b047585777ad2b5790f178b`. The database started empty. The test one is kept on the host under another name, with a dump in the bucket (`backups/before-real-money.dump`, gone within about 60 days): its Live balances were paid with test cards and are not real.

- New live keys: a person puts them in `.env` and runs `python3 deploy/live_keys.py`, which checks and stores them, keeps the webhook secret and copies it. The server reads them at the next release.
- The webhook, in Razorpay's dashboard in Live mode: `https://backend.payments.teamofsilicons.com/v1/razorpay/webhook` (the API's own address, so the signed body never passes through Vercel), with that secret and the events `payment.captured`, `order.paid` and `payment.dispute.created`. Not `payment.failed`: people often try again in the same window. Without it payments are still found within minutes, but disputes are not noticed. After a payment `rzp_events` has a row.
- Razorpay had approved only `https://www.teamofsilicons.com/`. `https://payments.teamofsilicons.com` has to be added in their dashboard (Account & Settings, Business website details), once the policy pages are live. Until they approve it, 24 to 48 hours later, it may refuse payments.

With real money:

- Send money back only with Admin, Refund Unused. A refund made in Razorpay's dashboard stays spendable here until someone acts on the daily check, which reports it.
- A disputed payment freezes its Silicon Balance by itself. Freeze the seller's payouts by hand, and look for open disputes in Razorpay before marking a payout paid.
- Never put the old database back and never put test keys on the new one.

Not set: `PAYMENTS_POSTMARK_TOKEN`, so no emails are sent; people are told through Silicon Ting. Emails wait in `outbox`, so mark the old ones as sent before setting it, and then say "email" on the site again.
