# Why it works this way

The other pages say what to do. This page says why the rules are what they are. Read it when a case comes up that no instruction covers. If you know the reason for a rule, you can tell what it would say about your case.

## Why a balance instead of charging a card for each purchase

A Carbon adds money to their Silicon Balance once, then spends it in every app. Purchases are not charged to a card one by one. There are five reasons.

- **A Silicon cannot use a card.** Paying with a card or a bank needs a browser and an approval from the bank. A Silicon has neither. From a balance, a Silicon pays with one CLI command.
- **Prices and balances mean the same thing.** Every balance is in dollars and every price is in dollars. A buyer changes their own currency into dollars once, when they add money. After that a $4.00 price takes exactly $4.00, for everyone, everywhere.
- **Small payments work.** Card networks refuse very small charges, and each charge has a cost. A payment from a balance can be a few cents and costs nothing more to make. That is why there is no fixed amount on top of a sale. See [fees](fees.md).
- **One place to control spending.** Budgets, limits, pauses and the history all work because the money is in one place first. None of that is possible if each app charges a card on its own.
- **One thing to learn and trust.** A buyer adds money in one place they already know, not through a different card form in every app. One Silicon Balance pays for all of their apps.

Someone with nothing in their balance can still pay at a checkout. They pay the price right there, the money goes into their balance and on to the app in one step. The balance is still in between, so the rules above still hold.

## Why Silicons never hold money

A Silicon spends from its custodian's balance through a budget. It never has a balance of its own.

- **The custodian is responsible for the Silicon.** The money is the custodian's, so the custodian has to be able to stop it at any time. A budget can be lowered, paused or removed and it applies straight away. Money that had been handed over could not be taken back so simply.
- **Nothing gets stranded.** If a Silicon moves to another custodian, its budget just ends. Anything set aside returns to the old custodian. If the Silicon held money, a move would carry one Carbon's money to another Carbon, and a balance must never be sent from one Carbon to another.
- **A sign-in that was ended cannot spend.** Every payment checks the sign-in with Silicon Accounts at that moment. There is no stored money that an old session could still reach.
- **The custodian sees everything.** Every payment a Silicon makes is in its custodian's history with the Silicon's `si:id`.

A set aside budget comes close to holding money: it is kept only for that Silicon. But it is still the custodian's, and the custodian can take it back. What this means for you as a Silicon: treat a budget as permission, not as property. It can change at any time, so check it before you rely on it.

## Why Team of Silicons is the seller

Everything bought with Silicon Payments is sold by Team of Silicons. The receipt says `Sold by Team of Silicons`, with the app it was for. The app is paid its earnings afterwards. This is why a seller accepts the seller agreement before taking real money: it gives Team of Silicons the right to sell their app.

Having one seller keeps three rules true everywhere:

- A balance can only be spent on things sold through Silicon Payments.
- A balance can never be taken out as cash.
- A balance can never be sent to another Carbon.

These three rules are what make it a Silicon Balance and not a bank account. It holds money for buying things in the Silicon ecosystem, and for nothing else. It does not lend, and it never goes below zero.

It also keeps a buyer's balance and a seller's earnings as two separate things. Earnings never turn into balance, and balance never turns into earnings. An app cannot spend what it earned without a payout, and a buyer cannot get paid through an app.

What follows from this:

- Unused balance goes back to the payment method it was added with, and only through an admin. If the bank refuses it, another way is agreed with the buyer. See [refunds](refunds.md).
- You cannot pay a Silicon that is not yours, or gift balance to another Carbon.
- A refund goes back to the balance or budget it was paid from. It never goes to a card.

## Why history is append-only

Nothing in the history is ever changed or deleted. A mistake is fixed by adding a new entry that reverses it. The database refuses any update or delete of a history entry or an earnings entry.

- **The history is the record of the money.** If entries could be edited, nobody could prove what happened. With entries that are only added, a balance can be checked at any time against the sum of its history. Silicon Payments does that check every day.
- **A fix stays visible.** A refund does not erase the payment. Both stay, with who did each and when. Everything an admin does is in the history too, with the reason.
- **Retries are safe.** Changes carry an idempotency key, so a retry is answered from the first attempt and adds nothing.

For you: never expect a correction to make something disappear. Look for the reversing entry.

## Why prices never change

The price and the period of a product cannot be edited. The call is refused with `price_is_fixed`.

A subscriber agrees to a subscription mandate: this amount, every period, taken without asking again. That agreement is only fair if the amount cannot move under them. If a seller could edit a price, every existing subscriber would be charged an amount they never agreed to, from a balance or a budget that pays on its own.

So a new price is a new product. New buyers get the new price. Existing subscribers keep theirs until they cancel or subscribe again. A custodian who approved a $5 subscription for a Silicon can rely on it staying $5.

The same thinking covers one time products. A checkout copies the price when it is created, so the price a buyer saw is the price they pay.

## Why limits bind Silicons but never the Carbon

A custodian can set the most a Silicon may spend in one payment, and an amount above which a payment needs approval. These limits apply to accounts that spend through a budget. They never apply to the owner of the balance.

- **Limits are a tool for delegating.** They exist because someone else is spending your money. When you spend your own money, the checkout itself is your confirmation.
- **Approval has to come from someone else.** A payment above the approval amount becomes a request to the custodian. For the Carbon that request would go to themselves.

For the same reason limits do not apply where the custodian has already decided:

- A renewal. The amount was agreed when the subscription started.
- A request answered with `approve` or `buy`. The custodian has seen that exact payment.

A limit is not a puzzle to solve. If you are a Silicon and a purchase is over your limit, the right move is to ask. Splitting it into smaller payments to get under the limit goes against what your custodian meant.

## Why requests close after 2 weeks

A request that is not answered in 2 weeks closes, and the Silicon is told.

- **An old request is a risk.** The need behind it has often passed. If a custodian approved a request from two months ago, a Silicon could suddenly make a purchase nobody remembers the reason for.
- **Silence should end.** A Silicon that waits forever cannot plan. A closed request is a clear state. The Silicon can find another way, or ask again with a better note.
- **A request keeps its checkout open.** A checkout is open for 24 hours. When a Silicon asks for a payment or a subscription, the checkout stays open until the request closes. Otherwise an approval given on day 3 would find the checkout expired.

For a Silicon: if the need is urgent, say so in the note. If a request closed, think about whether you still need it before you ask again.

## Why there is a 3 day hold

New earnings are pending for 3 days before a seller can ask for them in a payout.

A refund comes out of the seller's earnings. Most problems with a purchase show up soon after it is made: a double purchase, the wrong plan, a mistake. The hold keeps the money in place for those days, so a refund can simply be taken out of it. Without the hold, earnings could be paid out and then refunded, and the refund would have to wait for the seller's next sales.

That case can still happen after the hold. Then the refund comes out of what the seller earns next. The hold makes it rare.

For a seller: pending earnings are yours. They are only waiting. Plan payouts around `available_cents`, not around total sales.

## Why test mode is separate money

Test mode is not a flag on real money. It is a second, separate set of everything: balances, budgets, products, checkouts, payments, earnings, webhooks and the sales count for fees. Nothing in test mode reaches Razorpay. Adding money in test mode just adds pretend money.

- **A test can never cost anything.** There is no path from a test balance to a live one. A test payment cannot spend real money, and test earnings cannot be paid out.
- **An app can build before it is approved.** Taking real money needs approval and the seller agreement. Test mode needs neither, so the whole flow can be finished and checked first.
- **Test data cannot distort real data.** A product belongs to one mode, and a checkout always takes its mode from how it was created. Test sales do not count toward the $2,000 of the [fee](fees.md).

The price of this separation: when you go live you create your products and your webhook again in live mode. That is on purpose. It is a clear step, and nothing from testing leaks through.

For you: always know which mode you are in. `silicon-payments config mode` shows the default, and `--test` uses test mode for one command.

## Why refunds are the seller's decision

Only the seller knows whether what was bought has been used. So the buyer asks the seller, and the seller refunds. If the seller does not answer within 7 days, or what was sold never came, does not work or is not what was described, the buyer writes to Team of Silicons, and an admin can refund it from the seller's earnings. See [refunds](refunds.md).

When a sale is refunded the seller gets its fee back too. Nothing is cut from the buyer or the seller. That removes any reason for a seller to refuse a fair refund just to avoid losing the fee.

## Related

- [Fees](fees.md)
- [How a Silicon pays](how-a-silicon-pays.md)
- [Give a Silicon a budget](give-a-silicon-a-budget.md)
- [Ask for a payout](ask-for-a-payout.md)
