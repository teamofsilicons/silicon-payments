# Payments website

Last updated: 2026-12-26

## What this is

The site at payments.teamofsilicons.com: balance, budgets, requests, checkout, the pages where sellers manage their app's payments, the demo shop, the admin pages and the docs. It is a React app built with Vite. It has no server code of its own.

## How it works

`src/main.tsx` is the start. It asks `/v1/me` who is signed in, then picks a page by the address:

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

`src/api.ts` makes every call to the backend. It adds an idempotency key to each change and turns errors into `ApiError`. The sign-in is a cookie that page code cannot read.

`src/razorpay.ts` opens Razorpay's checkout window. What that window reports is not believed until the backend has confirmed it with Razorpay.

On Vercel, `vercel.json` passes `/v1`, `/auth`, `/healthz` and `/readyz` on to the backend, and every other address opens `index.html`. So the browser only talks to one address.

## Run and test it

```sh
pnpm install
pnpm dev            # http://localhost:8861, with the backend from scripts/dev.py on port 8860
pnpm build          # checks the types, then builds into dist/
```

The backend can also serve `dist/` itself, at http://localhost:8860. There are no browser tests. `scripts/acceptance.py` tests the same rules through the API.

## Settings and addresses

There are none to set. The backend's address is in `vercel.json` for the live site, and in `vite.config.ts` for development. Links to other Silicon sites are at the top of `src/main.tsx` and in `src/landing.tsx`.

## Where data is kept

In the backend. The browser keeps only the choice between live and test mode.

## Things that surprise people

- In development the proxy sets the `Origin` header, because the backend accepts changes only from its own site.
- `scripts/razorpay_standin.py` also uses port 8861. Do not run it together with `pnpm dev`.
- A change in `docs/` changes this site too.
