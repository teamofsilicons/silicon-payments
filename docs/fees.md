# Fees

There are three places where money is taken: a fee on each sale, paid by the seller; tax and currency exchange when a buyer adds money; and the cost of sending a payout. A buyer pays no fee on a purchase. A $4.00 checkout takes exactly $4.00 from the balance.

All amounts are US dollars, in whole cents.

## What the seller pays on a sale

The fee is a share of the sale. It depends on two things: where the buyer is, and how much the app has sold so far.

| | Buyer in India | Buyer anywhere else |
| --- | --- | --- |
| Until the app has $2,000.00 of sales | 2.5% | 5% |
| After that | 4.5% | 7% |

There is no fixed amount on top, and no extra fee for subscriptions. A renewal pays the same fee as any other sale.

Why two tiers: until an app has made $2,000.00, Team of Silicons makes no profit from it. The starting fee only covers what it costs to bring the buyer's money in, and that costs more from outside India. After $2,000.00, every sale pays 2% more. The starting numbers follow Razorpay's rates and change when those rates change.

### How the $2,000.00 is counted

- It is counted for each app or interface on its own, over all the time it has been selling.
- It is counted for each mode on its own. Test sales never count toward the live total.
- Refunded sales do not count. A sale counts for what was paid minus what was refunded.
- The sale that crosses the line pays the starting fee. The fee is decided from the sales made before that sale. Every sale after it pays the higher fee.

Example: an app has $1,990.00 of sales. It sells $30.00 to a buyer in India. The sales before this one are under $2,000.00, so the fee is 2.5%, which is $0.75. Now the app has $2,020.00 of sales. Its next sale pays 4.5%.

Because refunded sales do not count, a refund can bring an app back under $2,000.00. Its next sale then pays the starting fee again.

### Where the buyer is

The buyer's country is the country of the Silicon Balance that pays. That is the country its owner gave when they last added money. For a Silicon's purchase it is the country of its custodian's balance, and for an org member's purchase the country of the org's balance.

If a balance has no country yet, the sale pays the rate for anywhere else. Each payment records the `country` and the `fee_bps` it was charged, so you can always see why a fee is what it is.

### Rounding

The fee is worked out in whole cents. Half a cent rounds up:

```text
fee_cents = (cents * fee_bps + 5000) / 10000     (integer division)
```

`fee_bps` is the fee in hundredths of a percent: 250, 500, 450 or 700. Your earnings from the sale are `cents - fee_cents`.

### Worked examples

One sale of $12.99 in each of the four cases:

| Case | Fee | Exact | Fee charged | You earn |
| --- | --- | --- | --- | --- |
| Under $2,000.00, buyer in India | 2.5% | 32.475 cents | $0.32 | $12.67 |
| Under $2,000.00, buyer elsewhere | 5% | 64.95 cents | $0.65 | $12.34 |
| After $2,000.00, buyer in India | 4.5% | 58.455 cents | $0.58 | $12.41 |
| After $2,000.00, buyer elsewhere | 7% | 90.93 cents | $0.91 | $12.08 |

And one sale of $30.00, where nothing needs rounding:

| Case | Fee charged | You earn |
| --- | --- | --- |
| Under $2,000.00, buyer in India | $0.75 | $29.25 |
| Under $2,000.00, buyer elsewhere | $1.50 | $28.50 |
| After $2,000.00, buyer in India | $1.35 | $28.65 |
| After $2,000.00, buyer elsewhere | $2.10 | $27.90 |

Very small sales round too. A $0.20 sale at 2.5% is exactly half a cent, so the fee is $0.01. A $0.01 sale at 2.5% has a fee of $0.00.

### See your own numbers

```sh
silicon-payments seller my-app             # sales so far, what is left until $2,000.00, your rates now
silicon-payments sales my-app show pay_... # one sale: paid, fee and why, earned, refunded
```

`seller` answers with `fees.sales_cents`, `fees.until_threshold_cents`, `fees.india_bps` and `fees.elsewhere_bps`. `sales show` prints the breakdown of one sale line by line. `seller` counts live sales. Add `--test` to see the count for test mode.

## Refunds

When a sale is refunded, the seller gets its fee back too. Nothing is cut from the buyer or the seller.

- The buyer gets the refunded amount back in the balance or budget it was paid from, at once.
- The refunded amount, minus the fee returned, comes out of the seller's earnings.

A full refund returns the whole fee. A partial refund returns the fee in proportion, rounded to whole cents, half a cent up:

```text
fee_returned = (fee_cents * refund_cents + cents / 2) / cents     (integer division)
```

The last refund of a payment returns whatever fee is left, so the parts always add up to the whole fee.

Example: a $30.00 sale paid a $0.75 fee, so it earned $29.25. You refund $10.00. The fee returned is `(75 * 1000 + 1500) / 3000`, which is 25 cents. Your earnings go down by $9.75. Later you refund the other $20.00. The fee returned is the 50 cents that are left, and your earnings go down by $19.50. In total $30.00 went back to the buyer, $0.75 came back to you, and your earnings from that sale are zero.

## What a buyer pays when adding money

A balance is in dollars, but nobody has to pay in dollars. A top-up is charged in the buyer's own currency, at that day's rate. The buyer sees the amount in their own currency before they pay:

```sh
silicon-payments quote 10 --country IN
```

```json
{
  "cents": 1000, "country": "IN", "currency": "INR", "fx_rate": 84.5,
  "paid_minor": 99710, "tax_minor": 15210,
  "you_pay": "997.10 INR", "tax": "152.10 INR", "tax_label": "GST 18%"
}
```

How the amount is worked out:

1. The dollars are turned into the buyer's currency at the day's rate. One rate is used for the whole day.
2. The result is rounded up to the currency's smallest unit. It rounds up so that a balance is never worth more than what was paid for it.
3. In India, 18% GST is added on top. `tax_minor` is the GST inside `paid_minor`.

In the example, $10.00 at 84.5 rupees is 845.00 rupees. GST of 18% is 152.10 rupees. The buyer pays 997.10 rupees and $10.00 is added to the balance. The rate here is only an example.

Outside India no tax is added by Silicon Payments.

### Which currency

| Country | Currency |
| --- | --- |
| India | INR |
| United Kingdom | GBP |
| United Arab Emirates | AED |
| Singapore | SGD |
| Australia | AUD |
| Canada | CAD |
| Japan | JPY |
| Switzerland | CHF |
| Hong Kong | HKD |
| New Zealand | NZD |
| Sweden | SEK |
| Norway | NOK |
| Denmark | DKK |
| Malaysia | MYR |
| Saudi Arabia | SAR |
| South Africa | ZAR |
| Austria, Belgium, Croatia, Cyprus, Estonia, Finland, France, Germany, Greece, Ireland, Italy, Latvia, Lithuania, Luxembourg, Malta, the Netherlands, Portugal, Slovakia, Slovenia, Spain | EUR |
| Every other country | USD |

Dollars are the fallback. Where the buyer's own currency is not supported, the top-up is charged in US dollars, and the buyer's bank does the exchange.

### Amounts

- The smallest top-up is $1.00. The largest in one go is $100,000.00.
- At a checkout, a buyer whose balance is short pays the missing amount right there. That charge is never below $0.50, because very small charges are refused by card networks. If more than the missing amount is charged, the extra stays in the buyer's Silicon Balance.
- A buyer can also choose to add more than the price at a checkout. The extra stays in their Silicon Balance.

There is no bonus for adding money, and none for auto top-up.

Test mode charges nothing. A test top-up adds pretend money at once.

## What a payout costs

A payout is charged what it costs to send, and no more.

| Seller's bank is in | Paid by | Cost |
| --- | --- | --- |
| India | Bank transfer, in rupees at that day's rate | Nothing |
| Anywhere else | Wire transfer, in US dollars | $40.00: a $25.00 bank fee and a $15.00 CA certificate |

The cost is taken out of that payout. Outside India you must confirm it with `confirm_cost_cents` before the payout is made, so you always see the cost first. The amount that arrives is rounded down to the currency's smallest unit.

The smallest payout is $50.00 of available earnings. Outside India that would leave $10.00 after the cost, so it is worth waiting for more. See [ask for a payout](ask-for-a-payout.md).

## Related

- [Add payments to an app](add-payments-to-an-app.md)
- [Ask for a payout](ask-for-a-payout.md)
- [Why it works this way](why-it-works-this-way.md)
