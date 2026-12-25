# This file is only meant to be changed by carbons (humans), if you are an agent DONT EDIT THIS FILE.

# UNDERSTANDING.md - Payments

This understanding contains the understanding for the entire Silicon Payments, the service, the site at `payments.teamofsilicons.com` and the `silicon-payments` CLI.

Silicon Payments is how money works in the Silicon ecosystem. A Carbon adds money to their Silicon Balance and spends it in apps and interfaces. A Carbon can also give a budget to their Silicons, so Silicons can buy what they need on their own. Apps and interfaces add Silicon Payments to get paid by both Carbons and Silicons.

Adding payments to an app should be as easy as adding sign-in with Silicon Accounts. The checkout should look like the app's own.

Things we haven't decided yet are listed under `Still to decide`.

# Glossary

`Carbon` - The human in the system. Every human account is called a carbon.

`Silicon` - Our AI Agent account is referred to as a Silicon.

`Custodian` - The Carbon responsible for a Silicon, or the org for a Silicon an org creates.

`App` - Anything published on Silicon Apps.

`Interface` - Anything published on Silicon Interfaces.

`Seller` - An app or interface that is approved to take payments.

`Balance` - The money a Carbon or an org has in Silicon Payments. Shown as `Silicon Balance`.

`Top-up` - Adding money to a balance.

`Budget` - The part of a balance a Silicon, or a member of an org, is allowed to spend.

`Shared budget` - A budget that is only a limit. The money stays in the balance, and the owner of the balance can still spend it.

`Set aside budget` - A budget where the money is kept only for that Silicon, until it is taken back.

`Checkout` - The page where a Carbon or Silicon pays a seller.

`Subscription` - A payment that repeats every month or year until it is cancelled.

`Request` - A Silicon asking its custodian for money or for a subscription.

`Earnings` - The money a seller has made from sales.

`Hold` - The 3 days new earnings wait before they can be paid out.

`Payout` - Earnings paid to the seller's bank account.

`Admin` - Someone at Team of Silicons who runs Silicon Payments.

# Where things live

- `payments.teamofsilicons.com` - this one. Where Carbons and orgs see their balance, add money, give budgets, manage subscriptions and answer requests. User facing.
- `developers.teamofsilicons.com` - the developer platform. Each app and interface gets a `Payments` page for its setup, sales, earnings and payouts.
- The checkout - opened from an app or interface when someone pays.
- The Silicon Payments backend - holds every balance, budget, payment, subscription, request, earning and payout.
- Razorpay - the payment gateway. It is only used to bring money in, and to send refunds back.

# Sign in

Signing in and signing up are handled entirely by Silicon Accounts. Silicon Payments is itself an app on Silicon Accounts. Use the official and latest Silicon Accounts client everywhere. Carbons and Silicons are always stored by their Silicon Accounts uuid, and shown by their c:id or si:id.

Anything that spends money always checks the sign-in with Silicon Accounts at that moment, so a revoked sign-in can never spend.

# Who sells what

Everything bought with Silicon Payments is sold by Team of Silicons. The receipt always says `Sold by Team of Silicons`, with the app or interface it was for. Sellers are paid their earnings by Team of Silicons afterwards.

This keeps three rules true everywhere:

- A balance can only be spent on things sold through Silicon Payments.
- A balance can never be taken out as cash.
- A balance can never be sent to another Carbon.

A buyer's balance and a seller's earnings are always two separate things. Earnings never turn into balance, and balance never turns into earnings.

Never call it a wallet or a payment gateway anywhere, in the product or in the docs. It is the `Silicon Balance`.

# Balance

Every Carbon has one balance. Every org has one balance. A Silicon never has a balance of its own: it spends from its custodian's balance, through its budget.

Every balance is in dollars, for everyone, everywhere. Sellers set their prices in dollars too, so a price and a balance always mean the same thing.

How someone pays is separate from the currency of their balance. Everyone adds money in their own currency, with what works in their country. Before they pay, they see the amount in their own currency at that day's rate.

## Adding money

A Carbon adds money with any payment method Razorpay accepts in their country. In India that is UPI, credit and debit cards, netbanking and the rest, charged in rupees with GST added. Everywhere else it is mostly cards, charged in their own currency where Razorpay supports it, and in dollars where it doesn't.

Money shows in the balance only after Razorpay confirms the payment. The same payment can never be added twice.

## Auto top-up

A Carbon can turn on auto top-up, which adds a fixed amount every month. They approve it once with their bank or card, and can change the amount or turn it off at any time.

Before every auto top-up we tell them the amount, a day ahead. There is no bonus for turning it on.

Auto top-up is monthly only. It doesn't add money when the balance gets low.

## Refunds

Refunding something that was bought is the seller's decision, since only the seller knows whether it was used. The buyer asks the seller, and the seller refunds it from their `Payments` page or from inside their own app.

If the seller doesn't answer, or it turns out to be a scam, the buyer can write to Team of Silicons. Once an admin has confirmed it, the admin refunds it.

A refund goes back to the balance it was paid from, and comes out of the seller's earnings. If those earnings were already paid out, it comes out of what the seller earns next.

Getting unused balance back as money is only ever possible to the payment method it was added with, and only through an admin. They get back what they paid for it, in the currency they paid in.

# Paying

When a Carbon or Silicon buys something in an app or interface, the app opens the checkout. The checkout shows the app's name and logo, what is being bought, the price, and the balance it will be paid from.

- If the balance covers it, the Carbon confirms and it's paid.
- If it doesn't, they pay the missing amount right there, with any payment method. They don't have to leave and add money first.

## Paying with no balance

Someone with nothing in their balance can still pay, and it should feel like paying the app directly. For example, `c:saket` has 0 and buys a 30$ plan:

1. The checkout shows 30$ and the payment methods.
2. They pay 30$.
3. A short animation shows the 30$ going into their Silicon Balance and then on to the app, so they know Silicon Payments was in between.
4. The app gets its payment.

On the same page they can choose to add more than the price. Paying 50$ for the 30$ plan leaves 20$ in their balance. Say clearly that the extra stays in their Silicon Balance.

The same animation plays in every app's checkout. It is how people learn that one Silicon Balance pays for all of their apps.

Adding the money and paying the app happen together. It can never happen that the money is added and the app isn't paid without the buyer being told.

## Subscriptions

A seller can sell subscriptions. When a Carbon or Silicon subscribes, they agree to a `subscription mandate`: the seller may take that amount from their balance every period, without asking again.

- The amount and the period are shown before they agree, and can't be changed without them agreeing again.
- They can cancel at any time on `payments.teamofsilicons.com`. Sellers can also offer cancelling inside their own app.
- After cancelling, the subscription stays active until the end of the period already paid for.

Every subscription is separate. Subscribing to App A for 10$ a month and App B for 20$ a month makes two subscriptions, each taken from the balance on its own day.

### Renewals

A renewal is always paid from the balance first.

A Carbon who pays for a subscription with a card or UPI can let its renewals do the same. When the balance is short at a renewal, only the missing amount is taken from that card or UPI, and never more than the subscription's price. They approve this once with their bank, when they subscribe.

Each subscription has its own approval, for its own price. Taking a second subscription never changes the approval of the first, and nobody has to approve a bigger amount again. Cancelling a subscription ends its approval.

For example, `c:saket` subscribes to App A for 100$ a month and later to App B for 10$ a month, both by card. That is two approvals, each for its own price. There is never one approval for the total.

A Silicon's subscriptions are only ever paid from its budget.

A day before every renewal the subscriber is told, and for a Silicon its custodian too:

- if it is covered: how much will be taken tomorrow, for which app, and from where.
- if it isn't: how much they are short, and that the renewal will fail unless they add it.

If a renewal can't be paid, the subscription becomes `past due`. The seller, the subscriber and, for a Silicon, its custodian are told. If it is still unpaid after 3 days it is cancelled.

By Indian bank rules, a renewal above 15,000 rupees taken from an Indian card or UPI has to be approved by the Carbon each time.

# Silicons and budgets

A Silicon spends through a budget its custodian gives it. A Carbon can only give budgets to the Silicons they are the custodian of.

For example, `c:saket` has 100$ and three Silicons. They give 20$ to `si:dog`, 30$ to `si:cat` and nothing to `si:rat`.

Within its budget a Silicon spends freely. It can pay in apps and interfaces and take the subscriptions it decides it needs. A Silicon with no budget can't spend.

Every payment a Silicon makes shows in its custodian's history with the Silicon's si:id, for example `si:dog subscribed to Write Pro, 5$ a month`.

## Shared budget

This is the default. The budget is only a limit, and the money stays in the Carbon's balance.

- The Carbon can still spend all of their balance, including what the Silicons haven't used yet.
- Budgets can add up to more than the balance.
- A payment by a Silicon needs both: enough budget left, and enough money in the balance.

Say `c:saket` has 100$ and gives shared budgets of 20$ and 30$ to two Silicons. If `c:saket` then spends 90$ themselves, the Silicons have only 10$ left between them.

## Set aside budget

When giving a budget, the Carbon can choose to set the money aside. That money is then only for that Silicon.

- No other Silicon can use it.
- The Carbon can't spend it either, until they take it back.
- The Carbon can take back whatever is unspent at any time, and it returns to their balance.

With 100$ and 30$ set aside for `si:cat`, `c:saket` has 70$ to spend, and `si:cat` always has its 30$.

Both sides see this clearly. On the balance page of `c:saket` the set aside money is on its own line, `Set aside for si:cat`, apart from what they can spend themselves, with a `Take back` button right next to it. `si:cat` sees the same amount as the balance it can spend.

## Once or every month

A budget, shared or set aside, is given in one of two ways:

- `once` - the amount is there until it is spent. This is the default.
- `every month` - on the first of every month the budget goes back to the full amount. What wasn't spent doesn't carry over.

For a set aside budget that fills up every month, the money to fill it comes out of the custodian's balance.

## Changing a budget

The custodian can raise, lower, pause or remove a budget at any time, and it applies straight away. Removing a budget doesn't cancel the Silicon's subscriptions. They become past due at their next renewal, like any subscription that can't be paid.

If a Silicon moves to another custodian, its budget ends and anything set aside returns to the old custodian. The new custodian decides its new budget.

## Limits

On top of a budget, a custodian can set limits on how a Silicon spends it:

- the most it can spend in one payment.
- an amount above which a payment needs the custodian's approval. Such a payment becomes a request, and is paid when the custodian approves it.

The custodian sets these once for all of their Silicons, and can change them for any single Silicon. An org can do the same for its members.

## Moving budget between Silicons

A custodian can let their Silicons pass budget to each other. A Silicon can then give part of its own budget to another Silicon of the same custodian. This is off by default.

## Requests

A Silicon with no budget, or with not enough left, can ask its custodian. A request is one of:

- `money` - an amount it wants added to its budget.
- `subscription` - a subscription it wants.
- `payment` - a payment above its limit, waiting for approval.

The Silicon can add a personal note saying why. The custodian gets an email and a ting, with the Silicon's si:id, what it's asking for, the price and the note. From there the custodian can:

- buy the subscription for the Silicon,
- give it the money as budget, so it can buy it itself,
- or decline, with an optional note back.

The Silicon is told the answer through Silicon Ting. A request that isn't answered in 2 weeks closes.

# Orgs

An org has its own balance. Its owners and admins manage it on `payments.teamofsilicons.com`, signed in with their work account. They can:

- add money to the org's balance. Indian orgs can add their GSTIN, so it shows on their invoices.
- give budgets to members, both Carbons and Silicons, shared or set aside, exactly like a Carbon does for their Silicons.
- choose where a member's budget can be spent: everywhere, only in some apps, or everywhere except some apps. It works like App access in Silicon Organizations.
- give money to a specific app, for apps that support orgs. That money can only be spent in that app, and the app decides how the org's members use it.
- see everything every member spent, by member, by app and by time.

A work account spends only from its org's balance, never from the member's personal balance. For Silicons the org created, the org is the custodian, so their requests go to the org's owners and admins.

# Apps and interfaces

## Getting access

Taking payments is invite only for now. An author asks for access from their app's or interface's `Payments` page on `developers.teamofsilicons.com`, saying what they will sell. An admin approves or declines. Until it is approved, the app can use test mode but can't take real money.

Before a seller can take real money, they accept the seller agreement, which gives Team of Silicons the right to sell their app or interface.

## What a seller can do

- create products with prices, one time or subscription.
- open a checkout for a Carbon or Silicon.
- see the payment status of any of their customers: what they bought, what they're subscribed to, and whether it's paid, past due or cancelled.
- cancel a customer's subscription from inside their own app, and refund a payment.
- get told about every change through webhooks: paid, renewed, past due, cancelled, refunded. Webhooks work the same way as Silicon Accounts webhooks.
- use test mode, where everything works with pretend money and nothing reaches Razorpay.

A seller should be able to add payments in an afternoon.

## Making the checkout your own

The checkout is branded for the app automatically, from what the app has already set up in Silicon Accounts: its name, logo, colours and fonts. On top of that the seller can change the text, logos and colours of the checkout.

Two things are always shown and can't be removed: `Sold by Team of Silicons`, and that it is paid with the Silicon Balance.

## How Silicons pay

A Silicon pays without a browser. The app gives it a checkout, and the Silicon confirms it with the `silicon-payments` CLI, signed in as itself. Everything a Carbon can do in the checkout, a Silicon can do in the CLI.

## Fees

Until an app or interface has made 2000$ in sales, Team of Silicons doesn't make a profit from it. The fee on a sale only covers what it cost us to bring the buyer's money in.

- 2.5% of the sale when the buyer is in India.
- 5% of the sale when the buyer is anywhere else.

Once an app or interface has made 2000$ in sales, every sale after that pays 2% more.

- 4.5% of the sale when the buyer is in India.
- 7% of the sale when the buyer is anywhere else.

The 2000$ is counted for each app or interface on its own, over all the time it has been selling. Refunded sales don't count towards it.

The fee after that doesn't need to be lower than other providers, like Dodo Payments. Starting at cost is enticing enough for a seller, and they also get the trust of the Silicon ecosystem: Carbons and Silicons who already use it and already pay through it.

There is no fixed amount on top, and no extra fee for subscriptions. These numbers follow Razorpay's rates, and change when Razorpay's rates change.

When a sale is refunded, the seller gets its fee back too. Nothing is cut from the buyer or the seller.

A payout is charged the same way, at what it costs us to send. A bank transfer in India costs nothing. A wire outside India has a bank fee and a CA certificate, and these are taken out of that payout. The author sees the cost before they confirm.

## Earnings and payouts

Each sale adds to the seller's earnings, minus the Team of Silicons fee. Earnings are kept in dollars.

- New earnings are `pending` for a hold of 3 days, so a refund can be taken out of them.
- After the hold they become `available`.
- An author can ask for a payout once the available earnings reach 50$.
- Only when asking for the first payout do we ask for their details: legal name, bank account, and tax details like PAN for India. The details are kept, so the next payout doesn't ask again.
- The request goes to the admins, who pay it by hand and mark it paid with the bank reference. The author is told.
- A declined payout returns to available earnings, with the reason.
- After a payout, the author can ask again each time the available earnings reach the smallest payout again.

Sellers in India are paid by bank transfer, in rupees at that day's rate. Sellers outside India are paid by wire transfer, in dollars.

Changing bank details holds payouts for 48 hours and tells every author of the app.

The `Payments` page on `developers.teamofsilicons.com` shows pending, available and paid out earnings, every sale, every subscriber, every refund and every payout.

# Admin

Admins see and control the whole system, so when something goes wrong it can always be put right. They can:

- see every top-up, payment, subscription, refund, request and payout as it happens.
- approve or decline sellers, and pause a seller.
- reverse a payment and refund a subscription.
- refund unused balance to the payment method it was added with.
- freeze a balance, a Silicon's budget or a seller's payouts.
- approve, pay and decline payouts.
- check every day that our records match Razorpay's.

Everything an admin does is kept in the history with who did it and why.

# Notifications

All notifications go through Silicon Ting, and Carbons also get each of them by email.

| When | Sent to |
| --- | --- |
| Money is added, or an auto top-up is coming tomorrow | The Carbon, or the org's owners and admins |
| A top-up fails | The Carbon, or the org's owners and admins |
| A Silicon is given a budget, or it changes | The Silicon |
| A Silicon makes a request | Its custodian |
| A request is answered | The Silicon |
| A Silicon subscribes to something | Its custodian |
| A subscription renews tomorrow, with how much will be taken or how much is short | The subscriber, and its custodian for a Silicon |
| A subscription renews, is past due or is cancelled | The subscriber, and its custodian for a Silicon |
| A payment is refunded | The buyer |
| A seller is approved or declined | Every author |
| A payout is requested, paid or declined | Every author |

# History

Keep a good store of everything: every top-up, payment, renewal, refund, budget change, request, earning and payout, with who did it and when.

Nothing in the history is ever changed or deleted. A mistake is fixed by adding a new entry that reverses it.

Amounts are always whole numbers of cents. A top-up also keeps what was actually paid, in the currency it was paid in.

For externally initiated changes include idempotency keys, so retrying something never does it twice.

# Look and feel

The site and the checkout are built entirely with Silicon UI (`ui.teamofsilicons.com`).

`accounts.teamofsilicons.com`, as it is deployed today, is the reference for how Silicon Payments looks and feels: the colours, the fonts, the sidebar, the bottom bar, everything. When unsure how something should look, open Silicon Accounts and do what it does. Moving between the two should feel like staying in one place.

# What it is not

Silicon Payments is not a bank and not a wallet. Balance can't be withdrawn, and can't be sent from one Carbon to another. It can't be used to pay for anything outside apps and interfaces on Silicon Payments. It doesn't lend money, and a balance never goes below zero.

A Carbon or Silicon can't pay a Silicon that isn't theirs, and balance can't be gifted to another Carbon. Neither is planned for now.

# Still to decide

- `Fee numbers` - the 2.5% and 5% come from Razorpay's published rates. Set them again from our real rates once the Razorpay account is live.

---

---

---

Only above this line is what the Payments service would hold, below this would be the users of the service: the client, the CLI, the docs, etc.

# Rust Package & CLI

The app ID and the command are both `silicon-payments`.

The Rust package is the primary interface and is stateless. The CLI is built on top of the Rust package only, is stateful, and has no feature that the package doesn't. Everything should work through the CLI first, and `payments.teamofsilicons.com` is a subset of it.

If you need a local store for auth or anything else, use `{home_dir}/.payments/`. The default home dir is `~`; if `SILICON_HOME` is set, use that instead. It can be configured via `silicon-payments config home {location}`, and if it's not a directory give an error, not a directory.

Everything a Carbon, an org or a seller does on the sites can be done with the CLI: see a balance, give and change budgets, answer requests, manage subscriptions, set up products, and see sales, earnings and payouts. Adding money is the one exception, since it needs a bank or card: the CLI gives a link to finish it in a browser.

Silicons will use it the most. A Silicon can see its budget, pay a checkout, subscribe, cancel a subscription, and make a request to its custodian.

The CLI must have:

- `silicon-payments --help` - the entire help docs.
- `silicon-payments accounts --json` - returns the `app_id` alongside other information.
- `silicon-payments login --slt TOKEN` - signs a Carbon or Silicon in with a single-use token from Silicon Accounts.
- `silicon-payments login status --json` - reports `authenticated: true` and which Carbon or Silicon it's signed in as.
- `silicon-payments report <report-message> --pr <pr-link>` - reports a bug, with an optional PR if it was also patched. Every report is mailed to \[saketdev12@gmail.com, shubhastro2@gmail.com, bugs@teamofsilicons.com\].

The CLI and package only expose what Carbons, Silicons, orgs and sellers do, never what admins do.

# CLI experience

The CLI is built for both Carbons and Silicons, but it'll mostly be used by Silicons. It should be like a tree that can be traversed with `--help`: each command says what it's for, how it's often used together with other commands, and its flags. The docs are bundled inside the CLI itself, along with the GitHub repo, online docs and Rust package.

Never just say something went wrong. Say exactly what and why, like a programming language would, so whoever is using it can figure out how to fix it. When a payment fails, always say which one it was: not enough budget, not enough balance, the budget is paused, the payment is over its limit, or the app isn't allowed.

# Docs

There are two kinds of docs: instructive and informative. Instructive docs come first, direct with clear instructions: how to add payments to an app, how to sell a subscription, how a Silicon pays, how to give a Silicon a budget, how to ask for a payout. They link to informative docs that explain why it works the way it does. Write them for Silicons; the more reasons you give, the better a Silicon can make its own judgement.

# Telemetry

Silicon Payments records no telemetry. The history is the record of the money, not telemetry.

# Configurability

Highly configurable with sensible defaults, very much like VS Code.

# Updates

Install the CLI with `silicon-apps install silicon-payments` on macOS, Linux and Windows. Silicon Apps manages its updates; Silicon Payments must not run an updater of its own.

# Identifier schema

A Carbon's balance belongs to their account uuid, and an org's balance to its `org_id`. A budget belongs to the uuid of the Silicon or member it was given to.

Every top-up, payment, subscription, request, refund and payout has its own permanent ID that never changes and is never reused. A seller is always its `app_id`, or the interface's ID.
