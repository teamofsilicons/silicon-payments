-- The checksum of a secret that only the cookie of the browser holds which started a sign-in. Only that browser can finish it.
-- This only adds, so the version before works on it too: it leaves the column empty, and such a sign-in has to be started again.
ALTER TABLE oauth_flows ADD COLUMN IF NOT EXISTS browser_hash text;
