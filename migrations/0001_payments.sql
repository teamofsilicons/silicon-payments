-- Silicon Payments. Amounts are whole cents (USD) unless a column says `_minor` (the paid currency's
-- smallest unit). Times are unix seconds. `mode` is 'live' or 'test' (pretend money, never Razorpay).

CREATE TABLE identities (
  uuid text PRIMARY KEY,
  public_id text NOT NULL,
  kind text NOT NULL,                       -- carbon | silicon
  profile jsonb NOT NULL,
  email text,
  custodian text,                           -- a Silicon's custodian Carbon uuid
  org_id text,                              -- the org this account works for (work accounts, org Silicons)
  org_admin boolean NOT NULL DEFAULT false, -- an owner or admin of that org
  updated_at bigint NOT NULL
);
CREATE INDEX identities_public_id ON identities(public_id);
CREATE INDEX identities_custodian ON identities(custodian);

CREATE TABLE sessions (
  hash text PRIMARY KEY, owner text NOT NULL, tokens text NOT NULL,
  created_at bigint NOT NULL, expires_at bigint NOT NULL, revoked boolean NOT NULL DEFAULT false
);
CREATE TABLE oauth_flows (
  state_hash text PRIMARY KEY, verifier text NOT NULL, session_token text NOT NULL, return_to text NOT NULL DEFAULT '/',
  created_at bigint NOT NULL, finished boolean NOT NULL DEFAULT false
);

-- Idempotency: one saved answer per (caller, key).
CREATE TABLE operations (
  scope text NOT NULL, key text NOT NULL, request text NOT NULL,
  status int, response text, created_at bigint NOT NULL,
  PRIMARY KEY (scope, key)
);

CREATE TABLE balances (
  id text PRIMARY KEY,
  owner_kind text NOT NULL,                 -- carbon | org
  owner_id text NOT NULL,                   -- account uuid | org_id
  mode text NOT NULL,
  cents bigint NOT NULL DEFAULT 0 CHECK (cents >= 0),   -- a balance never goes below zero
  country text,                             -- ISO-3166 alpha-2 of where the owner pays from
  gstin text,
  frozen boolean NOT NULL DEFAULT false,
  max_payment_cents bigint,                 -- limits for every Silicon / member of this balance
  approval_above_cents bigint,
  allow_passing boolean NOT NULL DEFAULT false,
  created_at bigint NOT NULL,
  UNIQUE (owner_kind, owner_id, mode)
);

CREATE TABLE topups (
  id text PRIMARY KEY,
  balance_id text NOT NULL REFERENCES balances(id),
  mode text NOT NULL,
  actor text NOT NULL,
  cents bigint NOT NULL CHECK (cents > 0),  -- dollars that reach the balance
  currency text NOT NULL,                   -- what the buyer is charged in
  paid_minor bigint NOT NULL,               -- total charged, tax included
  tax_minor bigint NOT NULL DEFAULT 0,      -- GST inside paid_minor
  fx_rate double precision NOT NULL,        -- currency units per dollar that day
  country text NOT NULL,
  purpose text NOT NULL,                    -- add_money | checkout | auto_topup | renewal
  checkout_id text,
  subscription_id text,
  mandate text,                             -- subscription | auto_topup: this payment also approves later charges
  rzp_customer_id text,
  rzp_order_id text UNIQUE,
  rzp_payment_id text UNIQUE,               -- the same payment can never be added twice
  method text, international boolean, card_network text, card_type text,
  rzp_fee_paise bigint, rzp_tax_paise bigint,   -- what Razorpay charged us (fee includes its GST), always in paise
  cost_cents bigint,                        -- rzp_fee_paise in cents at that day's rate
  settled_paise bigint,                     -- what Razorpay counts the payment as in rupees, before its fee
  fx_loss_cents bigint,                     -- what Razorpay's own exchange rate cost us against that day's rate (0 for rupees)
  status text NOT NULL,                     -- created | paid | failed
  refunded_cents bigint NOT NULL DEFAULT 0, -- unused balance sent back to the payment method
  failure text,
  created_at bigint NOT NULL, paid_at bigint
);
CREATE INDEX topups_balance ON topups(balance_id, created_at DESC);

CREATE TABLE auto_topups (
  balance_id text PRIMARY KEY REFERENCES balances(id),
  cents bigint NOT NULL, currency text NOT NULL, country text NOT NULL,
  status text NOT NULL,                     -- pending | active | off
  rzp_customer_id text, rzp_token_id text, max_minor bigint,
  next_at bigint, reminded_for bigint, last_error text,
  created_at bigint NOT NULL, updated_at bigint NOT NULL
);

CREATE TABLE budgets (
  id text PRIMARY KEY,
  balance_id text NOT NULL REFERENCES balances(id),
  holder text NOT NULL,                     -- the Silicon or member this budget is for
  kind text NOT NULL,                       -- shared | set_aside
  cadence text NOT NULL,                    -- once | monthly
  amount_cents bigint NOT NULL CHECK (amount_cents >= 0),
  spent_cents bigint NOT NULL DEFAULT 0,    -- shared: spent from this budget in its current period
  held_cents bigint NOT NULL DEFAULT 0 CHECK (held_cents >= 0),   -- set aside: the money kept for the holder
  status text NOT NULL DEFAULT 'active',    -- active | paused | removed
  frozen boolean NOT NULL DEFAULT false,
  max_payment_cents bigint, approval_above_cents bigint,
  scope text NOT NULL DEFAULT 'everywhere', -- everywhere | only | except
  scope_apps jsonb NOT NULL DEFAULT '[]',
  period text NOT NULL,                     -- YYYY-MM the budget was last filled for
  created_at bigint NOT NULL, updated_at bigint NOT NULL
);
CREATE UNIQUE INDEX budgets_live ON budgets(balance_id, holder) WHERE status <> 'removed';
CREATE INDEX budgets_holder ON budgets(holder) WHERE status <> 'removed';

-- Org money given to one app: only spendable there, and the app decides how members use it.
CREATE TABLE app_funds (
  balance_id text NOT NULL REFERENCES balances(id), app_id text NOT NULL,
  cents bigint NOT NULL DEFAULT 0 CHECK (cents >= 0), updated_at bigint NOT NULL,
  PRIMARY KEY (balance_id, app_id)
);

CREATE TABLE sellers (
  app_id text PRIMARY KEY,
  kind text NOT NULL DEFAULT 'app',         -- app | interface
  name text NOT NULL DEFAULT '',
  status text NOT NULL DEFAULT 'none',      -- none | requested | approved | declined | paused
  sells text, requested_by text, requested_at bigint, decided_by text, decided_at bigint, decline_reason text,
  agreement_by text, agreement_at bigint,
  checkout jsonb NOT NULL DEFAULT '{}',     -- the seller's own text, logo and colours for the checkout
  payouts_frozen boolean NOT NULL DEFAULT false,
  payout_details text, payout_country text, payout_details_at bigint,   -- details are sealed
  created_at bigint NOT NULL
);

CREATE TABLE products (
  id text PRIMARY KEY, app_id text NOT NULL, mode text NOT NULL,
  name text NOT NULL, description text NOT NULL DEFAULT '',
  cents bigint NOT NULL CHECK (cents > 0),
  kind text NOT NULL,                       -- one_time | subscription
  period text,                              -- month | year
  active boolean NOT NULL DEFAULT true, created_at bigint NOT NULL
);
CREATE INDEX products_app ON products(app_id, mode);

CREATE TABLE checkouts (
  id text PRIMARY KEY, app_id text NOT NULL, mode text NOT NULL,
  product_id text, name text NOT NULL, description text NOT NULL DEFAULT '',
  cents bigint NOT NULL CHECK (cents > 0),
  kind text NOT NULL, period text,
  customer text,                            -- when set, only this account may pay
  status text NOT NULL DEFAULT 'open',      -- open | paid | expired | cancelled
  success_url text, cancel_url text, metadata jsonb NOT NULL DEFAULT '{}',
  payment_id text, subscription_id text,
  created_at bigint NOT NULL, expires_at bigint NOT NULL, paid_at bigint
);
CREATE INDEX checkouts_app ON checkouts(app_id, mode, created_at DESC);

CREATE TABLE subscriptions (
  id text PRIMARY KEY, app_id text NOT NULL, mode text NOT NULL,
  product_id text, name text NOT NULL,
  cents bigint NOT NULL, period text NOT NULL,
  subscriber text NOT NULL, subscriber_kind text NOT NULL,
  via_budget boolean NOT NULL DEFAULT false, -- a Silicon's own subscription: only ever paid from its budget
  balance_id text NOT NULL REFERENCES balances(id),
  status text NOT NULL,                     -- active | past_due | cancelled
  cancel_at_period_end boolean NOT NULL DEFAULT false,
  period_start bigint NOT NULL, period_end bigint NOT NULL,
  past_due_since bigint, cancelled_at bigint, cancel_reason text,
  -- the subscriber's own approval for this one subscription, never for more than its price
  rzp_customer_id text, rzp_token_id text, mandate_currency text, mandate_max_minor bigint,
  reminded_for bigint, metadata jsonb NOT NULL DEFAULT '{}',
  created_at bigint NOT NULL
);
CREATE INDEX subscriptions_due ON subscriptions(period_end) WHERE status <> 'cancelled';
CREATE INDEX subscriptions_subscriber ON subscriptions(subscriber);
CREATE INDEX subscriptions_app ON subscriptions(app_id, mode);

CREATE TABLE payments (
  id text PRIMARY KEY, app_id text NOT NULL, mode text NOT NULL,
  checkout_id text, product_id text, subscription_id text,
  description text NOT NULL,
  kind text NOT NULL,                       -- one_time | subscription | renewal | org_fund
  buyer text NOT NULL, buyer_kind text NOT NULL,
  paid_by text NOT NULL,                    -- who confirmed it (the buyer, or a custodian buying for a Silicon)
  balance_id text NOT NULL REFERENCES balances(id),
  budget_id text,
  cents bigint NOT NULL CHECK (cents > 0),
  fee_bps int NOT NULL, fee_cents bigint NOT NULL,
  country text,                             -- the buyer's country, which decides the fee
  refunded_cents bigint NOT NULL DEFAULT 0, fee_refunded_cents bigint NOT NULL DEFAULT 0,
  topup_id text,                            -- the top-up made at the checkout to cover it, if any
  available_at bigint NOT NULL,             -- when the 3 day hold ends
  metadata jsonb NOT NULL DEFAULT '{}',
  created_at bigint NOT NULL
);
CREATE INDEX payments_app ON payments(app_id, mode, created_at DESC);
CREATE INDEX payments_buyer ON payments(buyer, created_at DESC);
CREATE INDEX payments_balance ON payments(balance_id, created_at DESC);

CREATE TABLE refunds (
  id text PRIMARY KEY, payment_id text NOT NULL REFERENCES payments(id), app_id text NOT NULL, mode text NOT NULL,
  cents bigint NOT NULL CHECK (cents > 0), fee_cents bigint NOT NULL,
  by_kind text NOT NULL, by text NOT NULL, reason text NOT NULL DEFAULT '',
  created_at bigint NOT NULL
);

CREATE TABLE requests (
  id text PRIMARY KEY, silicon text NOT NULL, balance_id text NOT NULL REFERENCES balances(id),
  kind text NOT NULL,                       -- money | subscription | payment
  cents bigint NOT NULL, checkout_id text, note text NOT NULL DEFAULT '',
  status text NOT NULL DEFAULT 'open',      -- open | approved | declined | closed
  answer text, answer_note text, answered_by text,
  created_at bigint NOT NULL, expires_at bigint NOT NULL, answered_at bigint
);
CREATE INDEX requests_balance ON requests(balance_id, status);

-- A seller's earnings. Entries are only ever added.
CREATE TABLE earnings (
  id bigserial PRIMARY KEY, app_id text NOT NULL, mode text NOT NULL,
  kind text NOT NULL,                       -- sale | refund | payout | payout_returned
  cents bigint NOT NULL,                    -- signed
  payment_id text, payout_id text,
  available_at bigint NOT NULL, created_at bigint NOT NULL
);
CREATE INDEX earnings_app ON earnings(app_id, mode);

CREATE TABLE payouts (
  id text PRIMARY KEY, app_id text NOT NULL,
  cents bigint NOT NULL CHECK (cents > 0),  -- earnings taken
  cost_cents bigint NOT NULL,               -- what it costs to send, taken out of this payout
  currency text NOT NULL, fx_rate double precision NOT NULL, paid_minor bigint NOT NULL,
  method text NOT NULL,                     -- bank_transfer | wire
  status text NOT NULL,                     -- requested | approved | paid | declined
  requested_by text NOT NULL, details text NOT NULL,
  bank_reference text, reason text, decided_by text,
  created_at bigint NOT NULL, decided_at bigint
);
CREATE INDEX payouts_app ON payouts(app_id, created_at DESC);

CREATE TABLE webhooks (
  app_id text NOT NULL, mode text NOT NULL, url text NOT NULL, secret text NOT NULL, updated_at bigint NOT NULL,
  PRIMARY KEY (app_id, mode)
);
CREATE TABLE deliveries (
  seq bigserial,                            -- the order they were made in
  id text PRIMARY KEY, app_id text NOT NULL, mode text NOT NULL,
  event_id text NOT NULL, type text NOT NULL, body text NOT NULL,
  status text NOT NULL DEFAULT 'pending',   -- pending | delivered | failed
  attempts int NOT NULL DEFAULT 0, next_at bigint NOT NULL, last_status int, last_error text,
  created_at bigint NOT NULL
);
CREATE INDEX deliveries_due ON deliveries(next_at) WHERE status = 'pending';

-- Notifications to send through Silicon Ting and by email.
CREATE TABLE outbox (
  id bigserial PRIMARY KEY, event_key text NOT NULL UNIQUE,
  channel text NOT NULL,                    -- ting | email
  recipient text NOT NULL,                  -- account uuid, or an email address
  type text NOT NULL, data jsonb NOT NULL,
  attempts int NOT NULL DEFAULT 0, next_at bigint NOT NULL, sent_at bigint, last_error text,
  created_at bigint NOT NULL
);
CREATE INDEX outbox_due ON outbox(next_at) WHERE sent_at IS NULL;

-- The history: every change to money, with who did it and why. Nothing here is ever changed or deleted.
CREATE TABLE history (
  id bigserial PRIMARY KEY, at bigint NOT NULL,
  kind text NOT NULL,
  actor text NOT NULL, actor_label text NOT NULL,   -- uuid and c:id / si:id / app id / 'system'
  balance_id text, app_id text, subject text,       -- subject: the Silicon or member it is about
  cents bigint NOT NULL DEFAULT 0,          -- change to the balance, signed
  ref text,                                 -- the top-up, payment, refund, budget, request, payout or subscription id
  summary text NOT NULL, reason text, data jsonb NOT NULL DEFAULT '{}',
  admin boolean NOT NULL DEFAULT false
);
CREATE INDEX history_balance ON history(balance_id, id DESC);
CREATE INDEX history_app ON history(app_id, id DESC);
CREATE FUNCTION history_is_permanent() RETURNS trigger AS $$
BEGIN RAISE EXCEPTION 'history is never changed or deleted; add an entry that reverses it'; END $$ LANGUAGE plpgsql;
CREATE TRIGGER history_permanent BEFORE UPDATE OR DELETE ON history FOR EACH ROW EXECUTE FUNCTION history_is_permanent();
CREATE TRIGGER earnings_permanent BEFORE UPDATE OR DELETE ON earnings FOR EACH ROW EXECUTE FUNCTION history_is_permanent();

CREATE TABLE fx_rates (day text NOT NULL, currency text NOT NULL, rate double precision NOT NULL, PRIMARY KEY (day, currency));

CREATE TABLE reconciliations (
  id bigserial PRIMARY KEY, day text NOT NULL, ok boolean NOT NULL, report jsonb NOT NULL, created_at bigint NOT NULL
);

CREATE TABLE rzp_events (id text PRIMARY KEY, type text NOT NULL, created_at bigint NOT NULL);
