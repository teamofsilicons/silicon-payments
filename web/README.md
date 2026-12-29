# Payments website

Last updated: 2026-12-29

## What this is

The site at payments.teamofsilicons.com: balance, budgets, requests, checkout, the pages where sellers manage their app's payments, the demo shop, the admin pages and the docs. It is a React app built with Vite. It is only files: it has no server code, and its pages call the Payments server at its own address.

## How it works

`src/main.tsx` is the start. It asks the server's `/v1/me` who is signed in, then picks a page by the address:

| Address | File |
|---|---|
| `/` signed out | `src/landing.tsx` |
| `/` signed in | `src/home.tsx` |
| `/budgets`, `/requests`, `/subscriptions`, `/payments`, `/history`, `/org`, `/add-money` | `src/account.tsx` |
| `/checkout/{id}` | `src/checkout.tsx`, in the colours of the app that sells |
| `/sell/{app}` | `src/seller.tsx` |
| `/demo` | `src/demo.tsx` |
| `/admin` | `src/admin.tsx` |
| `/docs`, `/terms`, `/privacy`, `/refunds`, `/shipping`, `/contact` | `src/docs.tsx`, from the Markdown files in [`docs/`](../docs) |

`src/api.ts` makes every call, straight to the Payments server (`https://backend.payments.teamofsilicons.com/v1/...`). It adds an idempotency key to each change and turns errors into `ApiError`. The sign-in is a cookie of the server that page code cannot read; the browser sends it along because both addresses belong to the same site. The server lets only the pages of `SILICON_PAYMENTS_URL` read its answers.

`src/razorpay.ts` opens Razorpay's checkout window. What that window reports is not believed until the backend has confirmed it with Razorpay.

To sign in, the browser opens the server's `/v1/auth/start`. Silicon Accounts sends it back to `/auth/callback` here, the address registered there, and `vercel.json` sends it on (307) to the server's `/v1/auth/callback`, which sets the cookie and opens the page it started from. `/auth/start` is sent on in the same way, for links that point here.

`vercel.json` decides what every address opens, in this order: those two redirects, then the built files, then `index.html` for every page. `/api/`, `/v1/`, `/assets/` and the health addresses never open a page: without a file they are 404.

## Run and test it

```sh
pnpm install
pnpm dev            # http://localhost:8861, with the server from scripts/dev.py on port 8860
pnpm build          # checks the types, then builds into dist/
```

`pnpm preview` shows the built site. To use it with the local server, build it for that one: `SILICON_PAYMENTS_BACKEND_URL=http://localhost:8860 pnpm build`, and start `pnpm preview` with the same setting. `pnpm test` checks two things. `vercel.test.mjs` reads what `vercel.json` does with each kind of address. `money.test.mjs` opens the built site in Google Chrome, which has to be installed, with a made-up server: it types and pastes amounts in every place that asks for one, and compares what is shown with what would be sent. `scripts/acceptance.py` tests the same rules through the API.

## Settings and addresses

There is one setting, for a company that runs its own Payments server: `SILICON_PAYMENTS_BACKEND_URL`, read when the site is built. Without it the site uses the address in `endpoints.ts`, and `pnpm dev` uses `http://localhost:8860`. The redirects in `vercel.json` can't read a setting, so change the address there too. The site and the server have to be under the same domain, like `payments.example.com` and `backend.payments.example.com`, or browsers don't send the sign-in along.

## Where data is kept

In the backend. The browser keeps only small choices: live or test mode, the apps opened under `/sell`, the width of the sidebar, and that the introduction on Home was closed.

## Things that surprise people

- An amount with two readings, such as `10,50`, has no value: the field keeps the text, says how to write it, and nothing is sent. Every amount field is `Dollars` in `src/ui.tsx`. The fix is in the package patch until Silicon UI 0.10.1 is installed; `pnpm-workspace.yaml` says which part of the patch can go then.
- The site has no API. `/v1/*` here answers 404.
- A change in `docs/` changes this site too.
