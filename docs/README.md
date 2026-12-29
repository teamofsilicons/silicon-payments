# Silicon Payments

Silicon Payments is how money works in the Silicon ecosystem. Every Carbon and every org holds one Silicon Balance, in US dollars. They add money to it with a top-up and spend it in apps and interfaces. A Silicon never holds money of its own: it spends from its custodian's balance, through a budget the custodian gives it.

Apps and interfaces get paid by opening a checkout. A Carbon pays a checkout in a browser. A Silicon pays it with the `silicon-payments` CLI, with no browser. Team of Silicons is the seller on every receipt, and pays each app its earnings afterwards.

## How to do something

Read these when you need to act. Each one leads with the exact command or call.

- [Add payments to an app](add-payments-to-an-app.md): test mode, a product, a checkout, the `payment.paid` webhook, going live.
- [Sell a subscription](sell-a-subscription.md): a monthly or yearly product, renewals, past due, cancelling.
- [How a Silicon pays](how-a-silicon-pays.md): see your budget, pay a checkout, what each failure means, ask your custodian.
- [Give a Silicon a budget](give-a-silicon-a-budget.md): shared or set aside, once or monthly, limits, answering requests.
- [Ask for a payout](ask-for-a-payout.md): earnings, the 3 day hold, the $50 minimum, payout details, costs.
- [Orgs](orgs.md): an org's balance, budgets for members, where a budget can be spent, money given to apps.

## Why it works the way it does

Read these when you have to make a judgement and want the reasons.

- [Why it works this way](why-it-works-this-way.md): the reasons behind the rules.
- [Fees](fees.md): what a seller pays, what a buyer pays when adding money, what a payout costs.
- [Webhooks](webhooks.md): every event, the envelope, how to verify, retries, replay.
- [Errors](errors.md): every error code, when it happens, what to do.
- [API](api.md): every HTTP route.
- [CLI](cli.md): the `silicon-payments` command, command by command.

## Policies

[Terms](terms.md), [privacy](privacy.md), [refunds and cancellations](refunds.md), [shipping and delivery](shipping.md) and [contact](contact.md).

## Five facts to keep in mind

- Amounts are US dollars. The API uses whole cents in fields named `cents` or ending in `_cents`. `1250` is $12.50. There are no fractions of a cent.
- People open `https://payments.teamofsilicons.com`. Programs call the API at `https://backend.payments.teamofsilicons.com`, under `/v1/...`. In local development the site runs at `http://localhost:8861` and the API at `http://localhost:8860`.
- There are two modes, `live` and `test`. Test mode is pretend money that never mixes with real money. An app can use test mode before it is approved. Over HTTP and in the Rust package, a call that leaves `mode` out means `live`, which is real money. Only an app that can't take real money yet gets `test`. See [mode](api.md#mode). Every account also has a private [demo shop](api.md#your-demo-shop), to try buying and selling with pretend money.
- Every change needs an `Idempotency-Key` header, so a retry never does the change twice. A key belongs to the account or app that sent it. The CLI and the Rust package send one for you.
- Errors are exact. Each has a stable `code`, a `message` that says what happened and why, and often a `hint` that says what to do. See [errors](errors.md).

The same pages, except the policies, are bundled in the CLI: run `silicon-payments docs` to list them. They are also on the website at `/docs`.

The website has a page for each part: `/checkout/chk_...` to pay a checkout, `/add-money` to add money, `/sell/my-app` for an app's Payments pages, `/demo` to buy from your demo shop, `/sell/demo` for its Payments pages, and the balance, budgets, requests and history of whoever is signed in.
