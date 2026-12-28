# silicon-payments-client

Last updated: 2026-12-29

## What this is

The Rust package for Silicon Payments. Apps use it in their backend to take payments, sell subscriptions and refund. The `silicon-payments` command is built on it too, and does nothing the package cannot.

## How it works

Everything is in `src/lib.rs`. `Client::new(address)` makes a client, and one method makes one HTTP call and returns the server's JSON. It keeps nothing between calls.

- `.session(token)` acts as a signed-in Carbon or Silicon. The token comes from `login`.
- `.proof(token)` acts as an app. The proof comes from Silicon Accounts, for `silicon-payments` with the scope `payments.sell`.
- `.with_key(key)` sets your own idempotency key for a change, so that a retry happens once, also with a newer session or proof. Without it every call gets a new random key.
- `send` is the method behind all others. Use it for an endpoint that has no method yet.
- `Error` has the server's `code`, `message` and `hint`. The codes are in [docs/errors.md](../../docs/errors.md).
- `verify_webhook` checks that a webhook really comes from Silicon Payments. Give it the raw body, before any JSON parsing.

The page at the top of `src/lib.rs` has a full example. The guide is [How to add payments to an app](../../docs/add-payments-to-an-app.md).

## Run and test it

```sh
cargo test -p silicon-payments-client
```

This also compiles the examples in the documentation.

## Settings and addresses

It reads no settings. You pass the address of the server; `BACKEND_URL` in `src/endpoints.rs` is the hosted one. Only `https` is accepted, except for localhost.

## Where data is kept

Nowhere. Keep session tokens and proofs safe yourself, and out of logs.

## Things that surprise people

- After a timeout, retry with the same key. A new key could pay twice.
- A body without `mode` means live, real money. Only an app that can't take real money yet gets test mode. Always send it.
- Most lists give the newest 50. For more, up to 500, use `send` with `limit`.
- An answer with `needs_approval: true` is not a payment. The Silicon's custodian has been asked first.
- Prices of a product never change. Make a new product instead.
