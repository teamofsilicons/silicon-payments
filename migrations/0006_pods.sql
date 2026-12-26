-- Several copies of the server run side by side. This only adds, so the version before it works on it too.
-- One name, one holder at a time, for a short while: refreshing a sign-in, finishing one, the daily check.
-- A copy that dies gives a lease back when its time is over.
CREATE TABLE IF NOT EXISTS leases (name text PRIMARY KEY, holder text NOT NULL, until bigint NOT NULL);
-- A charge nobody is there to confirm (a renewal, an auto top-up) is asked for once. The key says for what it is, so the
-- database refuses a second one: 'renewal:SUBSCRIPTION:PERIOD_END' or 'auto:BALANCE:NEXT_AT'. Empty for every other top-up.
ALTER TABLE topups ADD COLUMN IF NOT EXISTS charge_key text;
CREATE UNIQUE INDEX IF NOT EXISTS topups_charge_key ON topups(charge_key);
