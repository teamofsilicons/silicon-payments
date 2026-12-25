-- Every account has its own demo shop, `demo:<account uuid>`: a seller that only exists in test mode, so anyone can try
-- both sides of a payment. Its rows are made the first time it is used. A colon can't be in a real app id, so nobody can
-- register one, prove to be one, or have one approved.

-- Test mode was asked to make this subscription's renewals fail, until it is asked to pay it.
ALTER TABLE subscriptions ADD COLUMN test_fails boolean NOT NULL DEFAULT false;
-- A seller's own list of deliveries, newest first.
CREATE INDEX deliveries_app ON deliveries(app_id, mode, seq DESC);
