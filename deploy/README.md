# Deployment

Last updated: 2026-12-29

Silicon Payments runs at https://payments.teamofsilicons.com since 2026-12-10, and **takes real money with live Razorpay keys since 2026-12-25**. The site is on Vercel. The API is at https://backend.payments.teamofsilicons.com. Since 2026-12-26 it runs as pods in the cluster that all our backends share, in Mumbai, described in [silicon-infrastructure](https://github.com/teamofsilicons/silicon-infrastructure). Each serves only its own: the API has no pages, and the site has no API. The CLI, other apps and the site's pages all call backend.payments.teamofsilicons.com, and the sign-in cookie belongs to that name. The site is only files. Its two addresses for signing in, `/auth/start` and `/auth/callback`, are redirects to the API (`web/vercel.json`), so the return address at Silicon Accounts stays on payments.teamofsilicons.com. `SILICON_PAYMENTS_BACKEND_URL` is read when the site is built; nothing is set for our own.

This repo is public. Words in capitals, like `AUTHOR_ID`, stand for real values that are kept in the team's private notes. Never write them here.

| What | Where |
|---|---|
| API | app `payments` in silicon-infrastructure. [`pod.yaml`](pod.yaml) says what it needs. There, `apps/payments/production/settings.yaml` has its settings, and `release.yaml` the version that runs |
| Site | Vercel project `silicon-payments-web` (linked in `web/.vercel`), domain `payments.teamofsilicons.com` |
| DNS | Namecheap (`deploy/dns.py`): A `payments` to Vercel's `76.76.21.21`, CNAME `backend.payments` to the cluster's load balancer |
| Secrets | AWS Parameter Store, region `ap-south-1`, `/silicon/production/payments/NAME`: the names under `secrets` in `pod.yaml`, and `PAYMENTS_ADMINS` |
| Database | the cluster's Postgres, with its backups, both set up in silicon-infrastructure |
| Sign-in | app `silicon-payments` in Silicon Apps, private and unpublished, author `AUTHOR_ID`; return address `https://payments.teamofsilicons.com/auth/callback` |
| Names and photos | Silicon Accounts lists `silicon-payments` in its setting `ACCOUNTS_PROFILE_DIRECTORY_APP_IDS`. Without it an account lookup returns no name or photo, and Accounts refuses the list of a Carbon's Silicons (`GET /v1/accounts/{uuid}/silicons`), so Budgets offers only the Silicons that signed in here |

`stack.json`, `install.py`, `package.py`, `live_keys.py` and `switch.sh` belong to the server in us-east-2 that ran the API before. They don't reach the pods: don't use them.

## Release

**A merge to `main` releases the API with real money**, while the GitHub variable `SILICON_DEPLOYS` is `on`. [backend.yml](../.github/workflows/backend.yml) calls silicon-infrastructure, whose `DEPLOYS.md` describes every step:

1. A push to `staging` builds the image, runs all of [deploy/pods](pods/README.md) with it, and stores it. Nothing goes live.
2. A merge commit from `staging` to `main` puts that same image live. `migrate` runs first, then new copies start next to the old ones.
3. It is watched for 15 minutes. If it fails, the version before comes back by itself.

To go back by hand: `deploys/back.sh payments` in silicon-infrastructure. The database is never taken back, so a migration may only do what the version before can live with. `migrate` leaves changes it doesn't know as they are.

The site, by hand from `web/`: `vercel build --prod --yes && vercel deploy --prebuilt --prod --yes`. It needs no API release unless the API changed too. To see it first, run `vercel --yes` without `--prod`, but sign-in works only on payments.teamofsilicons.com. If `vercel build` stops with "Cannot find native binding", its install step removed the bundler's part for this Mac: run `pnpm install --frozen-lockfile --force`, set `installCommand` in `vercel.json` to `true` for that one build, and put it back.

Once, for the release in which pages call the API directly (written 2026-12-29): the API first, and the site right after it is live. The new API ends every sign-in, also those of the command line and of Silicons (`migrations/0007_end_old_sign_ins.sql`), and until the new site is there nobody can sign in with a browser. The new site needs the new API: with an older one no page works. So if the API goes back, also by itself, put the site back too, with `vercel rollback` from `web/`.

## Going live with real money

Switched on 2026-12-25, on the server before the pods, with `deploy/switch.sh` (kept as a record: don't run it again), release `5b3cc5b2719ddda79b047585777ad2b5790f178b`. The database started empty. The test one was kept on that server under another name, with a dump in the bucket (`backups/before-real-money.dump`, gone within about 60 days): its Live balances were paid with test cards and are not real.

- New live keys: a person puts them in Parameter Store and raises `secrets_version` in `apps/payments/production/settings.yaml` of silicon-infrastructure. New copies then start with them.
- The webhook, in Razorpay's dashboard in Live mode: `https://backend.payments.teamofsilicons.com/v1/razorpay/webhook` (the API's own address, so the signed body never passes through Vercel), with that secret and the events `payment.captured`, `order.paid` and `payment.dispute.created`. Not `payment.failed`: people often try again in the same window. Without it payments are still found within minutes, but disputes are not noticed. After a payment `rzp_events` has a row.
- Razorpay had approved only `https://www.teamofsilicons.com/`. `https://payments.teamofsilicons.com` has to be added in their dashboard (Account & Settings, Business website details), once the policy pages are live. Until they approve it, 24 to 48 hours later, it may refuse payments.

With real money:

- Send money back only with Admin, Refund Unused. A refund made in Razorpay's dashboard stays spendable here until someone acts on the daily check, which reports it.
- A disputed payment freezes its Silicon Balance by itself. Freeze the seller's payouts by hand, and look for open disputes in Razorpay before marking a payout paid.
- Never put the old database back and never put test keys on the new one.

Not set: `PAYMENTS_POSTMARK_TOKEN`, so no emails are sent; people are told through Silicon Ting. Emails wait in `outbox`, so mark the old ones as sent before setting it, and then say "email" on the site again.
