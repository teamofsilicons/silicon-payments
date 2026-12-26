# Payments website

Last updated: 2026-12-26

## What this is

The site at payments.teamofsilicons.com: balance, budgets, requests, checkout, the pages where sellers manage their app's payments, the demo shop, the admin pages and the docs. It is a React app built with Vite, with one small piece of server code that passes calls on to the Payments server.

## How it works

`src/main.tsx` is the start. It asks `/api/v1/me` who is signed in, then picks a page by the address:

| Address | File |
|---|---|
| `/` signed out | `src/landing.tsx` |
| `/` signed in, `/add-money` | `src/home.tsx` |
| Budgets, requests, history, subscriptions | `src/account.tsx` |
| `/checkout/{id}` | `src/checkout.tsx`, in the colours of the app that sells |
| `/sell/{app}` | `src/seller.tsx` |
| `/demo` | `src/demo.tsx` |
| `/admin` | `src/admin.tsx` |
| `/docs`, `/terms`, `/privacy`, `/refunds`, `/shipping`, `/contact` | `src/docs.tsx`, from the Markdown files in [`docs/`](../docs) |

`src/api.ts` makes every call, always to this site's own address, under `/api/v1/`. It adds an idempotency key to each change and turns errors into `ApiError`. The sign-in is a cookie that page code cannot read.

`src/razorpay.ts` opens Razorpay's checkout window. What that window reports is not believed until the backend has confirmed it with Razorpay.

`server/site.ts` answers those calls. It passes `/api/v1/*` and the two sign-in addresses, `/auth/start` and `/auth/callback`, on to the Payments server with only this site's own cookies, and answers 404 to anything else. On Vercel it is one function, `api/site.ts`, and `vercel.json` says which addresses reach it. Every other address opens `index.html`. So the browser only talks to one address, and the sign-in never leaves its cookie.

## Run and test it

```sh
pnpm install
pnpm dev            # http://localhost:8861, with the server from scripts/dev.py on port 8860
pnpm build          # checks the types, then builds into dist/
```

`pnpm preview` shows the built site, with the same server code. There are no browser tests. `scripts/acceptance.py` tests the same rules through the API.

## Settings and addresses

There is one setting, for a company that runs its own Payments server: `SILICON_PAYMENTS_BACKEND_URL`, read on every request. Without it the site uses the address in `endpoints.ts`, the only file that spells out addresses. In development it is `http://localhost:8860`.

## Where data is kept

In the backend. The browser keeps only the choice between live and test mode.

## Things that surprise people

- The site has no API for others. `/v1/*` here answers 404 and names the real address.
- `scripts/razorpay_standin.py` also uses port 8861. Do not run it together with `pnpm dev`.
- A change in `docs/` changes this site too.
